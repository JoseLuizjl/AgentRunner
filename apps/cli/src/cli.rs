use std::path::PathBuf;

use clap::{Args, Parser, Subcommand};
use clap_complete::Shell;

#[derive(Debug, Parser)]
#[command(
    name = "agent-runner",
    version,
    about = "Local-first orchestration and project organization for coding agents",
    long_about = "Agent Runner keeps project state, tasks, memory and verification evidence outside any single agent session, and runs authorized work through existing coding agents.",
    propagate_version = true
)]
pub struct Cli {
    #[command(flatten)]
    pub global: GlobalArgs,
    #[command(subcommand)]
    pub command: Command,
}

#[derive(Debug, Args)]
pub struct GlobalArgs {
    #[arg(long, global = true, help = "Emit machine-readable JSON")]
    pub json: bool,
    #[arg(
        long,
        short = 'p',
        global = true,
        env = "AGENT_RUNNER_PROJECT",
        help = "Project slug, key or path (defaults to the project containing the current directory)"
    )]
    pub project: Option<String>,
    #[arg(long, short = 'v', global = true, action = clap::ArgAction::Count, help = "Increase log verbosity")]
    pub verbose: u8,
}

#[derive(Debug, Subcommand)]
pub enum Command {
    #[command(about = "Check the local environment, database and installed tools")]
    Doctor,
    #[command(about = "Inspect, back up and verify local data")]
    Data {
        #[command(subcommand)]
        command: DataCommand,
    },
    #[command(about = "Generate shell completion scripts")]
    Completions {
        #[arg(value_enum)]
        shell: Shell,
    },
}

#[derive(Debug, Subcommand)]
pub enum DataCommand {
    #[command(about = "Show where Agent Runner stores its data")]
    Paths,
    #[command(about = "Write a consistent copy of the database")]
    Backup {
        #[arg(long, help = "Destination file (defaults to the backups directory)")]
        output: Option<PathBuf>,
    },
    #[command(about = "Run an integrity check on the database")]
    Check,
}
