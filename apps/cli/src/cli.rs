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
    #[command(about = "Register and scan workspace directories")]
    Workspace {
        #[command(subcommand)]
        command: WorkspaceCommand,
    },
    #[command(about = "Register, inspect and configure projects")]
    Project {
        #[command(subcommand)]
        command: ProjectCommand,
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

#[derive(Debug, Subcommand)]
pub enum WorkspaceCommand {
    #[command(about = "Register a directory that contains projects")]
    Add {
        path: PathBuf,
        #[arg(long)]
        name: Option<String>,
        #[arg(long, default_value_t = 4, value_parser = clap::value_parser!(u32).range(1..=12))]
        depth: u32,
        #[arg(
            long = "exclude",
            help = "Directory name or glob-like pattern (prefix* or *suffix) to skip; repeatable"
        )]
        exclusions: Vec<String>,
        #[arg(long, help = "Register the directory without scanning it now")]
        no_scan: bool,
    },
    #[command(about = "List registered workspaces")]
    List,
    #[command(about = "Discover projects in registered workspaces")]
    Scan { path: Option<PathBuf> },
    #[command(about = "Unregister a workspace (projects stay registered)")]
    Remove { path: PathBuf },
}

#[derive(Debug, Subcommand)]
pub enum ProjectCommand {
    #[command(about = "Register a project directory")]
    Add {
        #[arg(default_value = ".")]
        path: PathBuf,
        #[arg(long)]
        name: Option<String>,
    },
    #[command(about = "List registered projects")]
    List {
        #[arg(long, help = "Include missing and archived projects")]
        all: bool,
    },
    #[command(about = "Show a project's identity, components, documents and progress")]
    Inspect {
        project: Option<String>,
        #[arg(long, help = "Render as Markdown")]
        markdown: bool,
    },
    #[command(about = "Re-detect stack and re-index documentation")]
    Refresh { project: Option<String> },
    #[command(about = "Update the path of a project that was moved")]
    Move { project: String, new_path: PathBuf },
    #[command(about = "Change project settings")]
    Set {
        #[arg(long)]
        name: Option<String>,
        #[arg(long)]
        description: Option<String>,
        #[arg(long, help = "observer, assisted or autonomous")]
        mode: Option<String>,
        #[arg(long, help = "lightweight, structured or full")]
        level: Option<String>,
        #[arg(
            long = "profile",
            help = "Project profile; repeatable (replaces detected profiles)"
        )]
        profiles: Vec<String>,
    },
    #[command(about = "Approve the commands in .agent-runner/project.toml for execution")]
    Trust {
        #[arg(long, help = "Revoke trust instead")]
        revoke: bool,
    },
    #[command(
        about = "Unregister a project and delete its Agent Runner data (source files are untouched)"
    )]
    Remove {
        project: String,
        #[arg(
            long,
            help = "Confirm deletion of tasks, memory and sessions for this project"
        )]
        yes: bool,
    },
}
