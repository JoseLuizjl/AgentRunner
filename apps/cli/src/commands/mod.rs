mod data;
mod doctor;
mod project;
mod workspace;

use clap::CommandFactory;

use crate::app::App;
use crate::cli::{Cli, Command};
use crate::error::CliResult;

pub fn dispatch(app: &mut App, command: Command) -> CliResult {
    match command {
        Command::Doctor => doctor::run(app),
        Command::Data { command } => data::run(app, command),
        Command::Workspace { command } => workspace::run(app, command),
        Command::Project { command } => project::run(app, command),
        Command::Completions { shell } => {
            let mut command = Cli::command();
            clap_complete::generate(shell, &mut command, "agent-runner", &mut std::io::stdout());
            Ok(())
        }
    }
}
