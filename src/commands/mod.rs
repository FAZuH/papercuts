pub mod add;
pub mod doctor;
pub mod list;
pub mod mcp;
pub mod resolve;
pub mod schema;

use jiff::Timestamp;

use crate::cli::Cli;
use crate::cli::Command;
use crate::error::AppError;
use crate::error::AppResult;
use crate::output;

pub fn run(cli: Cli, now: Timestamp) -> AppResult<i32> {
    match cli.command {
        Command::Add(args) => add::run(args, cli.file, cli.pretty, now),
        Command::List(args) => list::run(args, cli.file, cli.pretty, now),
        Command::Resolve(args) => resolve::run(args, cli.file, cli.pretty, now),
        Command::Schema { target } => {
            output::write_success(schema::contract(target), cli.pretty, output::Meta::new())
                .map_err(|error| AppError::from_io(error, std::path::Path::new("stdout")))?;
            Ok(0)
        }
        Command::Doctor => doctor::run(cli.file, cli.pretty),
        Command::Mcp(args) => mcp::run(cli.file, args),
    }
}
