//! Quick Tear property models (tear-pbt): small generated event sequences
//! against the real fold, plus parse_since / compute_id laws.
//! State is tracked only where the fold's answer depends on history:
//! first-wins cut payload and the resolved-id set.

use std::cmp::Reverse;
use std::collections::BTreeMap;
use std::collections::HashSet;

use papercuts::CutRecord;
use papercuts::ItemStatus;
use papercuts::ResolveRecord;
use papercuts::Severity;
use papercuts::compute_id;
use papercuts::parse_since;
use papercuts::store::fold_bytes;
use tear_pbt::prelude::*;

const ID1: &str = "pc_000000000001";
const ID2: &str = "pc_000000000002";
const ID3: &str = "pc_000000000003";
const ORPHAN: &str = "pc_000000000099";
const TS: &str = "2026-07-09T00:00:00.000Z";

#[derive(Clone, Debug, PartialEq)]
enum Ev {
    Cut(&'static str, &'static str, Severity),
    Resolve(&'static str),
    Malformed,
    Unknown,
}

fn ev_line(ev: &Ev) -> String {
    match ev {
        Ev::Cut(id, text, severity) => serde_json::to_string(&CutRecord {
            kind: "cut".into(),
            id: id.to_string(),
            ts: TS.into(),
            agent: "tester".into(),
            text: text.to_string(),
            tags: vec![],
            severity: *severity,
            cwd: "/tmp".into(),
            repo: None,
            evidence: None,
        })
        .unwrap(),
        Ev::Resolve(id) => serde_json::to_string(&ResolveRecord {
            kind: "resolve".into(),
            id: id.to_string(),
            ts: TS.into(),
            agent: "tester".into(),
            note: None,
        })
        .unwrap(),
        Ev::Malformed => "nope".to_string(),
        Ev::Unknown => "{\"kind\":\"future\",\"id\":\"x\"}".to_string(),
    }
}

#[tear_pbt::test(runs = 200)]
fn fold_first_wins_and_resolve_anywhere() {
    let events = r#gen::vec(
        r#gen::constant_from([
            Ev::Cut(ID1, "first", Severity::Minor),
            Ev::Cut(ID1, "conflicting payload", Severity::Blocker),
            Ev::Cut(ID2, "second", Severity::Major),
            Ev::Cut(ID3, "third", Severity::Minor),
            Ev::Resolve(ID1),
            Ev::Resolve(ID2),
            Ev::Resolve(ORPHAN),
            Ev::Malformed,
            Ev::Unknown,
        ]),
        0..=12,
    );
    property(
        r#gen::tuple((events, r#gen::bool())),
        |_cx, (events, torn)| {
            let effective: &[Ev] = if torn && !events.is_empty() {
                &events[..events.len() - 1]
            } else {
                &events[..]
            };
            let mut first_text: BTreeMap<String, String> = BTreeMap::new();
            let mut resolved: HashSet<String> = HashSet::new();
            for ev in effective {
                match ev {
                    Ev::Cut(id, text, _) => {
                        first_text
                            .entry(id.to_string())
                            .or_insert_with(|| text.to_string());
                    }
                    Ev::Resolve(id) => {
                        resolved.insert(id.to_string());
                    }
                    Ev::Malformed | Ev::Unknown => {}
                }
            }
            // The physical file holds every event; torn mode only drops the
            // final unterminated line from the fold (modelled by `effective`).
            let mut bytes = events.iter().map(ev_line).collect::<Vec<_>>().join("\n");
            if !torn && !bytes.is_empty() {
                bytes.push('\n');
            }
            let folded = fold_bytes(bytes.as_bytes());
            prop_assert_eq!(folded.items.len(), first_text.len(), "bytes: {bytes:?}");
            for item in &folded.items {
                prop_assert_eq!(
                    item.cut.text,
                    first_text[&item.cut.id],
                    "first-wins text for {}; bytes: {bytes:?}",
                    item.cut.id
                );
                let want = if resolved.contains(&item.cut.id) {
                    ItemStatus::Resolved
                } else {
                    ItemStatus::Open
                };
                prop_assert_eq!(item.status, want, "status for {}", item.cut.id);
            }
            let keys: Vec<(Reverse<u8>, Reverse<&str>, &str)> = folded
                .items
                .iter()
                .map(|item| {
                    (
                        Reverse(item.cut.severity.rank()),
                        Reverse(item.cut.ts.as_str()),
                        item.cut.id.as_str(),
                    )
                })
                .collect();
            for pair in keys.windows(2) {
                prop_assert!(pair[0] < pair[1], "sort order violated: {:?}", pair);
            }
        },
    )
    .check();
}

#[tear_pbt::test(runs = 200)]
fn parse_since_relative_matches_clock_math() {
    let g = r#gen::tuple((r#gen::u32_range(0..=30), r#gen::bool()));
    property(g, |_cx, (n, days)| {
        let now: jiff::Timestamp = "2026-07-09T18:30:00Z".parse().unwrap();
        let input = if days {
            format!("{n}d")
        } else {
            format!("{n}h")
        };
        let got = parse_since(&input, now).unwrap();
        let hours = if days {
            i64::from(n) * 24
        } else {
            i64::from(n)
        };
        let want = now - jiff::SignedDuration::from_hours(hours);
        prop_assert_eq!(got, want, "input {input}");
    })
    .check();
}

#[tear_pbt::test(runs = 200)]
fn compute_id_is_deterministic_tag_order_insensitive_and_well_formed() {
    let g = r#gen::tuple((
        r#gen::alphanumeric().max_len(12),
        r#gen::vec(r#gen::constant_from(["a", "b", "c"]), 0..=4).map(|tags| {
            tags.into_iter()
                .map(str::to_string)
                .collect::<Vec<String>>()
        }),
    ));
    property(g, |_cx, (text, tags)| {
        let mut reversed = tags.clone();
        reversed.reverse();
        let a = compute_id(TS, "tester", &text, Severity::Minor, &tags);
        let b = compute_id(TS, "tester", &text, Severity::Minor, &reversed);
        prop_assert_eq!(a, b, "tag order changed id for text {text:?} tags {tags:?}");
        prop_assert_eq!(a.len(), 15, "id {a}");
        prop_assert!(a.starts_with("pc_"), "id {a}");
        prop_assert!(
            a[3..].bytes().all(|byte| byte.is_ascii_hexdigit()),
            "id {a}"
        );
    })
    .check();
}

#[tear_pbt::test(runs = 200)]
fn fold_never_panics_on_arbitrary_bytes_and_ids_stay_unique() {
    property(r#gen::bytes().max_len(200), |_cx, bytes| {
        let folded = fold_bytes(&bytes);
        let mut ids: Vec<&str> = folded
            .items
            .iter()
            .map(|item| item.cut.id.as_str())
            .collect();
        let count = ids.len();
        ids.sort();
        ids.dedup();
        prop_assert_eq!(ids.len(), count, "duplicate ids after fold of {bytes:?}");
        for item in &folded.items {
            prop_assert!(
                item.cut.ts.parse::<jiff::Timestamp>().is_ok(),
                "item ts must parse: {}",
                item.cut.ts
            );
        }
    })
    .check();
}

#[tear_pbt::test(runs = 200)]
fn fold_warning_counts_match_generated_anomalies() {
    let events = r#gen::vec(
        r#gen::constant_from([
            Ev::Cut(ID1, "first", Severity::Minor),
            Ev::Cut(ID1, "conflicting payload", Severity::Blocker),
            Ev::Cut(ID2, "second", Severity::Major),
            Ev::Cut(ID3, "third", Severity::Minor),
            Ev::Resolve(ID1),
            Ev::Resolve(ID2),
            Ev::Resolve(ORPHAN),
            Ev::Malformed,
            Ev::Unknown,
        ]),
        0..=12,
    );
    property(
        r#gen::tuple((events, r#gen::bool())),
        |_cx, (events, torn)| {
            let effective: &[Ev] = if torn && !events.is_empty() {
                &events[..events.len() - 1]
            } else {
                &events[..]
            };
            let mut cut_ids: HashSet<&str> = HashSet::new();
            let mut resolve_ids: HashSet<&str> = HashSet::new();
            let (mut malformed, mut unknown, mut dup_cuts, mut dup_resolves) = (0, 0, 0, 0);
            for ev in effective {
                match ev {
                    Ev::Cut(id, _, _) => {
                        if !cut_ids.insert(id) {
                            dup_cuts += 1;
                        }
                    }
                    Ev::Resolve(id) => {
                        if !resolve_ids.insert(id) {
                            dup_resolves += 1;
                        }
                    }
                    Ev::Malformed => malformed += 1,
                    Ev::Unknown => unknown += 1,
                }
            }
            let orphans = resolve_ids.difference(&cut_ids).count();
            let torn_count = if torn && !events.is_empty() { 1 } else { 0 };
            let mut expected: Vec<String> = Vec::new();
            for (count, label) in [
                (torn_count, "torn final line"),
                (malformed, "malformed line"),
                (unknown, "unknown event"),
                (dup_cuts, "duplicate cut"),
                (dup_resolves, "duplicate resolve"),
                (orphans, "orphan resolve"),
            ] {
                if count > 0 {
                    expected.push(format!(
                        "skipped {count} {label}{}",
                        if count == 1 { "" } else { "s" }
                    ));
                }
            }
            let mut bytes = events.iter().map(ev_line).collect::<Vec<_>>().join("\n");
            if !torn && !bytes.is_empty() {
                bytes.push('\n');
            }
            let folded = fold_bytes(bytes.as_bytes());
            prop_assert_eq!(
                folded.warnings,
                expected,
                "warning counts; bytes: {bytes:?}"
            );
        },
    )
    .check();
}
