use crate::cli::{ListArgs, OutputFormat, StatusFilter};
use crate::error::{AppError, AppResult};
use crate::output::{self, Meta};
use crate::store;
use crate::{ItemStatus, ListItem, Severity, parse_since};
use jiff::Timestamp;
use serde::{Deserialize, Serialize};
use std::io::{IsTerminal, Write};
use std::path::PathBuf;

#[derive(Debug, Serialize, Deserialize)]
pub struct ListData {
    pub items: Vec<ListItem>,
    pub count: usize,
    pub total: usize,
    pub truncated: bool,
}

pub fn run(
    args: ListArgs,
    file: Option<PathBuf>,
    global: bool,
    pretty: bool,
    now: Timestamp,
) -> AppResult<i32> {
    let resolved = store::discover(file, global)?;
    let mut warnings = Vec::new();
    let folded = match store::with_shared(&resolved.path, |log| {
        let bytes = store::read_bytes(log, &resolved.path)?;
        Ok(store::fold_bytes(&bytes))
    }) {
        Ok(folded) => folded,
        Err(error) if error.code == "not_found" && error.exit_code == 66 => {
            if resolved.explicit {
                return Err(AppError::not_found(
                    format!("papercuts file not found: {}", resolved.path.display()),
                    "Pass an existing --file PATH or run `papercuts add` to create a discovered default file.",
                ));
            }
            warnings.push("no papercuts file yet; papercuts add creates it".into());
            store::FoldResult::default()
        }
        Err(error) => return Err(error),
    };
    warnings.extend(folded.warnings);
    let since = args
        .since
        .as_deref()
        .map(|value| parse_since(value, now))
        .transpose()?;
    let mut items: Vec<_> = folded
        .items
        .into_iter()
        .filter(|item| match args.status {
            StatusFilter::Open => item.status == ItemStatus::Open,
            StatusFilter::Resolved => item.status == ItemStatus::Resolved,
            StatusFilter::All => true,
        })
        .filter(|item| {
            args.agent
                .as_ref()
                .is_none_or(|agent| &item.cut.agent == agent)
        })
        .filter(|item| {
            args.tag
                .as_ref()
                .is_none_or(|tag| item.cut.tags.contains(tag))
        })
        .filter(|item| {
            args.severity
                .is_none_or(|severity| item.cut.severity == severity)
        })
        .filter(|item| {
            since.is_none_or(|threshold| {
                item.cut
                    .ts
                    .parse::<Timestamp>()
                    .is_ok_and(|timestamp| timestamp >= threshold)
            })
        })
        .collect();
    let total = items.len();
    items.truncate(args.limit);
    let data = ListData {
        count: items.len(),
        total,
        truncated: total > items.len(),
        items,
    };
    if data.items.is_empty() {
        warnings.push("no papercuts matched; try --status all or broader filters".into());
    }
    match args.format {
        OutputFormat::Md => write_markdown(&data.items, &warnings)?,
        OutputFormat::Table => write_table(&data, &warnings, now)?,
        OutputFormat::Json => {
            let mut meta = Meta::new();
            meta.file = Some(resolved.path.to_string_lossy().into_owned());
            meta.warnings = warnings;
            output::write_success(data, pretty, meta)
                .map_err(|error| AppError::from_io(error, std::path::Path::new("stdout")))?;
        }
    }
    Ok(0)
}

fn write_markdown(items: &[ListItem], warnings: &[String]) -> AppResult<()> {
    let mut output = std::io::BufWriter::new(std::io::stdout().lock());
    for severity in [Severity::Blocker, Severity::Major, Severity::Minor] {
        let matching: Vec<_> = items
            .iter()
            .filter(|item| item.cut.severity == severity)
            .collect();
        if matching.is_empty() {
            continue;
        }
        writeln!(
            output,
            "## {}",
            match severity {
                Severity::Blocker => "Blocker",
                Severity::Major => "Major",
                Severity::Minor => "Minor",
            }
        )
        .map_err(|error| AppError::from_io(error, std::path::Path::new("stdout")))?;
        for item in matching {
            let id = if item.status == ItemStatus::Resolved {
                format!("~~{}~~", item.cut.id)
            } else {
                item.cut.id.clone()
            };
            let tags = if item.cut.tags.is_empty() {
                String::new()
            } else {
                format!(" ({})", item.cut.tags.join(","))
            };
            writeln!(
                output,
                "- [{id}] {} — {}, {}{tags}",
                item.cut.text, item.cut.agent, item.cut.ts
            )
            .map_err(|error| AppError::from_io(error, std::path::Path::new("stdout")))?;
        }
    }
    for warning in warnings {
        writeln!(output, "> note: {warning}")
            .map_err(|error| AppError::from_io(error, std::path::Path::new("stdout")))?;
    }
    Ok(())
}

const TABLE_AGE_MINUTE: i64 = 60;
const TABLE_AGE_HOUR: i64 = 60 * TABLE_AGE_MINUTE;
const TABLE_AGE_DAY: i64 = 24 * TABLE_AGE_HOUR;
const TABLE_AGE_YEAR: i64 = 365 * TABLE_AGE_DAY;

const TABLE_TEXT_WIDTH_DEFAULT: usize = 32;
const TABLE_TEXT_WIDTH_MIN: usize = 16;
const TABLE_TAGS_WIDTH_MIN: usize = 4; // the TAGS header itself
const TABLE_TAGS_WIDTH_MAX: usize = 24;
const TABLE_FIXED_WIDTH: usize = 15 + 8 + 8 + 4 + 12; // id, severity, status, age, agent
const TABLE_GUTTER_WIDTH: usize = 2 * 6; // between the seven columns

fn write_table(data: &ListData, warnings: &[String], now: Timestamp) -> AppResult<()> {
    let (text_width, tags_width) = table_column_widths(terminal_width(), &data.items);
    let mut output = std::io::BufWriter::new(std::io::stdout().lock());
    writeln!(
        output,
        "{:<15}  {:<8}  {:<8}  {:<4}  {:<12}  {:<tags_width$}  TEXT",
        "ID", "SEVERITY", "STATUS", "AGE", "AGENT", "TAGS"
    )
    .map_err(|error| AppError::from_io(error, std::path::Path::new("stdout")))?;
    for item in &data.items {
        let status = if item.status == ItemStatus::Resolved {
            "resolved"
        } else {
            "open"
        };
        let text = item
            .cut
            .text
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ");
        writeln!(
            output,
            "{:<15}  {:<8}  {:<8}  {:<4}  {:<12}  {:<tags_width$}  {}",
            item.cut.id,
            item.cut.severity.as_str(),
            status,
            render_age(&item.cut.ts, now),
            fit_cell(&item.cut.agent, 12),
            fit_cell(&item.cut.tags.join(","), tags_width),
            fit_cell(&text, text_width),
        )
        .map_err(|error| AppError::from_io(error, std::path::Path::new("stdout")))?;
    }
    if data.items.is_empty() {
        writeln!(output, "no matching papercuts")
            .map_err(|error| AppError::from_io(error, std::path::Path::new("stdout")))?;
    }
    if data.truncated {
        writeln!(output)
            .map_err(|error| AppError::from_io(error, std::path::Path::new("stdout")))?;
        writeln!(output, "… {} more (raise --limit)", data.total - data.count)
            .map_err(|error| AppError::from_io(error, std::path::Path::new("stdout")))?;
    }
    for warning in warnings {
        writeln!(output, "note: {warning}")
            .map_err(|error| AppError::from_io(error, std::path::Path::new("stdout")))?;
    }
    Ok(())
}

fn terminal_width() -> Option<usize> {
    if !std::io::stdout().is_terminal() {
        return None;
    }
    let mut window = libc::winsize {
        ws_row: 0,
        ws_col: 0,
        ws_xpixel: 0,
        ws_ypixel: 0,
    };
    // SAFETY: TIOCGWINSZ on stdout, a TTY here, only fills the winsize struct.
    let result = unsafe { libc::ioctl(libc::STDOUT_FILENO, libc::TIOCGWINSZ, &mut window) };
    (result == 0 && window.ws_col > 0).then_some(window.ws_col as usize)
}

fn table_column_widths(terminal: Option<usize>, items: &[ListItem]) -> (usize, usize) {
    let Some(width) = terminal else {
        return (TABLE_TEXT_WIDTH_DEFAULT, TABLE_TAGS_WIDTH_MAX);
    };
    let tags = items
        .iter()
        .map(|item| item.cut.tags.join(",").chars().count())
        .max()
        .unwrap_or(0)
        .clamp(TABLE_TAGS_WIDTH_MIN, TABLE_TAGS_WIDTH_MAX);
    let text = width
        .saturating_sub(TABLE_FIXED_WIDTH + TABLE_GUTTER_WIDTH + tags)
        .max(TABLE_TEXT_WIDTH_MIN);
    (text, tags)
}

fn render_age(ts: &str, now: Timestamp) -> String {
    let Ok(timestamp) = ts.parse::<Timestamp>() else {
        return "?".into();
    };
    let seconds = (now - timestamp).get_seconds().max(0);
    if seconds < TABLE_AGE_HOUR {
        format!("{}m", seconds / TABLE_AGE_MINUTE)
    } else if seconds < TABLE_AGE_DAY {
        format!("{}h", seconds / TABLE_AGE_HOUR)
    } else if seconds < TABLE_AGE_YEAR {
        format!("{}d", seconds / TABLE_AGE_DAY)
    } else {
        format!("{}y", seconds / TABLE_AGE_YEAR)
    }
}

fn fit_cell(value: &str, width: usize) -> String {
    if value.chars().count() <= width {
        return value.to_string();
    }
    let mut fitted: String = value.chars().take(width - 1).collect();
    fitted.push('…');
    fitted
}

#[cfg(test)]
mod tests {
    use super::*;

    fn item(tags: &[&str]) -> ListItem {
        ListItem {
            cut: crate::CutRecord {
                kind: "cut".into(),
                id: "pc_000000000000".into(),
                ts: "2026-08-22T00:00:00Z".into(),
                agent: "tester".into(),
                text: "text".into(),
                tags: tags.iter().map(|tag| tag.to_string()).collect(),
                severity: Severity::Minor,
                cwd: "/tmp".into(),
                repo: None,
                evidence: None,
            },
            status: ItemStatus::Open,
            resolution: None,
        }
    }

    #[test]
    fn table_columns_stay_fixed_when_output_is_piped() {
        let items = vec![item(&["cli", "grep"])];
        assert_eq!(
            table_column_widths(None, &items),
            (TABLE_TEXT_WIDTH_DEFAULT, TABLE_TAGS_WIDTH_MAX)
        );
    }

    #[test]
    fn table_text_takes_remaining_terminal_width() {
        let used = TABLE_FIXED_WIDTH + TABLE_GUTTER_WIDTH;
        let items = vec![item(&["cli", "grep"])];
        assert_eq!(table_column_widths(Some(120), &items), (120 - used - 8, 8));
        assert_eq!(table_column_widths(Some(200), &[]), (200 - used - 4, 4));
    }

    #[test]
    fn table_text_clamps_on_narrow_terminals() {
        let items = vec![item(&["a-very-long-tag-list"])];
        assert_eq!(
            table_column_widths(Some(60), &items),
            (TABLE_TEXT_WIDTH_MIN, 20)
        );
    }
}
