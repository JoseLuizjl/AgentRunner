mod data;
mod doctor;
mod export;
mod feature;
mod init;
mod milestone;
mod project;
mod prompt;
mod task;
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
        Command::Init {
            path,
            name,
            level,
            force,
        } => init::run(app, path, name, level, force),
        Command::Task { command } => task::run(app, command),
        Command::Feature { command } => feature::run(app, command),
        Command::Milestone { command } => milestone::run(app, command),
        Command::Prompt { command } => prompt::run(app, command),
        Command::Export { dir } => export::run(app, dir),
        Command::Completions { shell } => {
            let mut command = Cli::command();
            clap_complete::generate(shell, &mut command, "agent-runner", &mut std::io::stdout());
            Ok(())
        }
    }
}
