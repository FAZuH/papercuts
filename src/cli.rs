use std::net::SocketAddr;
use std::path::PathBuf;

use clap::Args;
use clap::Parser;
use clap::Subcommand;
use clap::ValueEnum;

use crate::Severity;

#[derive(Debug, Parser)]
#[command(
    name = env!("CARGO_PKG_NAME"),
    version,
    about,
    long_about = None,
    arg_required_else_help = true,
    subcommand_required = true,
    color = clap::ColorChoice::Never,
    rename_all = "kebab-case"
)]
pub struct Cli {
    #[arg(
        long,
        global = true,
        value_name = "PATH",
        help = "Explicit log file; overrides discovery; relative paths resolve against cwd"
    )]
    pub file: Option<PathBuf>,

    #[arg(
        long,
        global = true,
        help = "Pretty-print JSON output; no-op for raw formats"
    )]
    pub pretty: bool,

    #[command(subcommand)]
    pub command: Command,
}

#[derive(Debug, Subcommand)]
pub enum Command {
    #[command(alias = "log", about = "File a papercut ('-' reads text from stdin)")]
    Add(AddArgs),
    #[command(about = "List papercuts (default: open only, severity-first then newest)")]
    List(ListArgs),
    #[command(about = "Mark one or more papercuts resolved")]
    Resolve(ResolveArgs),
    #[command(about = "Print the machine contract for self-orientation")]
    Schema {
        #[arg(
            value_enum,
            default_value_t = SchemaTarget::All,
            help = "Which slice of the contract to print"
        )]
        target: SchemaTarget,
    },
    #[command(about = "Validate the log file (diagnose-only)")]
    Doctor,
    #[command(
        about = "Run the MCP server on stdio, or over HTTP with --http (tools: add/list/resolve/doctor/schema)"
    )]
    Mcp(McpArgs),
}

#[derive(Debug, Args)]
pub struct McpArgs {
    #[arg(long, help = "Serve JSON-RPC over HTTP POST /mcp instead of stdio")]
    pub http: bool,
    #[arg(
        long,
        value_name = "ADDR",
        help = "HTTP bind address (default 127.0.0.1:8787); requires --http"
    )]
    pub bind: Option<SocketAddr>,
    #[arg(
        long,
        value_name = "PATH",
        help = "File whose first line is the HTTP bearer token; requires --http"
    )]
    pub auth_token_file: Option<PathBuf>,
}

#[derive(Debug, Args)]
pub struct AddArgs {
    #[arg(value_name = "TEXT", help = "Papercut text; '-' reads from stdin")]
    pub text: Option<String>,
    #[arg(long, help = "Agent name; overrides detection and PAPERCUTS_AGENT")]
    pub agent: Option<String>,
    #[arg(long = "tag", help = "Tag; repeatable")]
    pub tags: Vec<String>,
    #[arg(
        long,
        value_enum,
        default_value_t = Severity::Minor,
        help = "How much it hurt; drives the severity-first sort"
    )]
    pub severity: Severity,
    #[arg(
        long,
        allow_hyphen_values = true,
        value_name = "TEXT",
        help = "Command that failed"
    )]
    pub cmd: Option<String>,
    #[arg(long = "exit", value_name = "N", help = "Command exit status")]
    pub exit_code: Option<i32>,
    #[arg(
        long,
        value_name = "PATH",
        help = "Read regular UTF-8 PATH (<=1 MiB); best-effort redaction; store sanitized value <=4096 bytes"
    )]
    pub stderr_file: Option<PathBuf>,
    #[arg(
        long,
        allow_hyphen_values = true,
        value_name = "TEXT",
        help = "Additional evidence or filing note"
    )]
    pub evidence: Option<String>,
    #[arg(long, help = "Validate and print the record without appending")]
    pub dry_run: bool,
}

#[derive(Debug, Args)]
pub struct ListArgs {
    #[arg(long, value_enum, default_value_t = StatusFilter::Open, help = "Filter by status")]
    pub status: StatusFilter,
    #[arg(long, help = "Filter by exact agent name")]
    pub agent: Option<String>,
    #[arg(long, help = "Filter by tag")]
    pub tag: Option<String>,
    #[arg(long, value_enum, help = "Filter by severity")]
    pub severity: Option<Severity>,
    #[arg(
        long,
        help = "Only cuts at or after this instant; full RFC3339, Nd, or Nh"
    )]
    pub since: Option<String>,
    #[arg(long, default_value_t = 50, help = "Max items to show")]
    pub limit: usize,
    #[arg(
        long,
        value_enum,
        default_value_t = OutputFormat::Json,
        help = "json envelope, or raw md/table for humans"
    )]
    pub format: OutputFormat,
}

#[derive(Debug, Args)]
pub struct ResolveArgs {
    #[arg(
        value_name = "ID",
        num_args = 1..,
        required = true,
        help = "One or more IDs or unique prefixes"
    )]
    pub ids: Vec<String>,
    #[arg(
        long,
        allow_hyphen_values = true,
        help = "Resolution note; leading hyphens accepted"
    )]
    pub note: Option<String>,
    #[arg(long, help = "Agent name; overrides detection and PAPERCUTS_AGENT")]
    pub agent: Option<String>,
    #[arg(long, help = "Show what would change without appending")]
    pub dry_run: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub enum StatusFilter {
    Open,
    Resolved,
    All,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub enum OutputFormat {
    Json,
    Md,
    Table,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub enum SchemaTarget {
    All,
    Record,
    Error,
    ExitCodes,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parser_covers_defaults_aliases_and_globals() {
        let cli =
            Cli::try_parse_from(["papercuts", "--file", "x", "log", "ouch", "--pretty"]).unwrap();
        assert!(cli.pretty);
        assert_eq!(cli.file, Some(PathBuf::from("x")));
        let Command::Add(args) = cli.command else {
            panic!("expected add")
        };
        assert_eq!(args.text.as_deref(), Some("ouch"));
        assert_eq!(args.severity, Severity::Minor);

        let cli = Cli::try_parse_from(["papercuts", "list"]).unwrap();
        let Command::List(args) = cli.command else {
            panic!("expected add")
        };
        assert_eq!(args.status, StatusFilter::Open);
        assert_eq!(args.limit, 50);
        assert_eq!(args.format, OutputFormat::Json);

        let cli = Cli::try_parse_from(["papercuts", "list", "--format", "table"]).unwrap();
        let Command::List(args) = cli.command else {
            panic!("expected list")
        };
        assert_eq!(args.format, OutputFormat::Table);
    }

    #[test]
    fn parser_accepts_mcp_http_flags() {
        let cli = Cli::try_parse_from(["papercuts", "mcp", "--http"]).unwrap();
        let Command::Mcp(args) = cli.command else {
            panic!("expected mcp")
        };
        assert!(args.http);
        assert_eq!(args.bind, None);
        assert_eq!(args.auth_token_file, None);

        let cli = Cli::try_parse_from([
            "papercuts",
            "mcp",
            "--http",
            "--bind",
            "127.0.0.1:9999",
            "--auth-token-file",
            "token.txt",
        ])
        .unwrap();
        let Command::Mcp(args) = cli.command else {
            panic!("expected mcp")
        };
        assert_eq!(args.bind.map(|addr| addr.port()), Some(9999));
        assert_eq!(args.auth_token_file, Some(PathBuf::from("token.txt")));
        assert!(Cli::try_parse_from(["papercuts", "mcp", "--bind", "not-an-addr"]).is_err());
    }

    #[test]
    fn parser_rejects_bad_values_and_missing_required_id() {
        assert!(Cli::try_parse_from(["papercuts", "list", "--format", "jsonl"]).is_err());
        assert!(Cli::try_parse_from(["papercuts", "add", "x", "--severity", "critical"]).is_err());
        assert!(Cli::try_parse_from(["papercuts", "resolve"]).is_err());
        assert!(Cli::try_parse_from(["papercuts"]).is_err());
    }

    #[test]
    fn parser_accepts_every_command_and_stdin_marker() {
        for args in [
            vec!["papercuts", "add", "-"],
            vec!["papercuts", "list", "--status", "all"],
            vec!["papercuts", "resolve", "abcd"],
            vec!["papercuts", "schema", "record"],
            vec!["papercuts", "doctor"],
        ] {
            assert!(Cli::try_parse_from(args).is_ok());
        }
    }

    #[test]
    fn parser_accepts_leading_hyphen_text_values_without_swallowing_following_options() {
        let cli = Cli::try_parse_from([
            "papercuts",
            "add",
            "text",
            "--cmd",
            "-tool arg",
            "--evidence",
            "--detail note",
            "--agent",
            "tester",
        ])
        .unwrap();
        let Command::Add(args) = cli.command else {
            panic!("expected add")
        };
        assert_eq!(args.cmd.as_deref(), Some("-tool arg"));
        assert_eq!(args.evidence.as_deref(), Some("--detail note"));
        assert_eq!(args.agent.as_deref(), Some("tester"));

        let cli = Cli::try_parse_from([
            "papercuts",
            "resolve",
            "abcd1234",
            "--note",
            "--retry after timeout",
            "--agent",
            "fixer",
        ])
        .unwrap();
        let Command::Resolve(args) = cli.command else {
            panic!("expected resolve")
        };
        assert_eq!(args.note.as_deref(), Some("--retry after timeout"));
        assert_eq!(args.agent.as_deref(), Some("fixer"));
    }
}
