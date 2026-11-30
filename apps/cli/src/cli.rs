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
    #[command(about = "Set up Agent Runner for the project in the current directory")]
    Init {
        #[arg(default_value = ".")]
        path: PathBuf,
        #[arg(long)]
        name: Option<String>,
        #[arg(long, help = "Organization level: lightweight, structured or full")]
        level: Option<String>,
        #[arg(long, help = "Overwrite an existing .agent-runner/project.toml")]
        force: bool,
    },
    #[command(about = "Create, schedule and track tasks")]
    Task {
        #[command(subcommand)]
        command: TaskCommand,
    },
    #[command(about = "Track features and their implementation maturity")]
    Feature {
        #[command(subcommand)]
        command: FeatureCommand,
    },
    #[command(about = "Group tasks into milestones or phases")]
    Milestone {
        #[command(subcommand)]
        command: MilestoneCommand,
    },
    #[command(about = "Store and version prompts and specifications")]
    Prompt {
        #[command(subcommand)]
        command: PromptCommand,
    },
    #[command(
        about = "Write portable PROJECT.md, ROADMAP.md, PROGRESS.md, TASKS.json and FEATURES.json"
    )]
    Export {
        #[arg(
            long,
            help = "Destination directory (defaults to the reports directory)"
        )]
        dir: Option<PathBuf>,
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

#[derive(Debug, Args)]
pub struct TaskFields {
    #[arg(long, short = 'd')]
    pub description: Option<String>,
    #[arg(long, help = "critical, high, medium or low")]
    pub priority: Option<String>,
    #[arg(
        long,
        help = "task, bug, feature, improvement, polish, refactor, debt, research, design, test, docs or chore"
    )]
    pub kind: Option<String>,
    #[arg(long = "label", short = 'l', help = "Repeatable")]
    pub labels: Vec<String>,
    #[arg(
        long = "accept",
        short = 'a',
        help = "Acceptance criterion; repeatable"
    )]
    pub acceptance: Vec<String>,
    #[arg(long)]
    pub feature: Option<String>,
    #[arg(long)]
    pub milestone: Option<String>,
    #[arg(long)]
    pub max_attempts: Option<u32>,
}

#[derive(Debug, Subcommand)]
pub enum TaskCommand {
    #[command(about = "Create a task")]
    Add {
        title: String,
        #[command(flatten)]
        fields: TaskFields,
        #[arg(
            long = "depends-on",
            help = "Task key this task depends on; repeatable"
        )]
        depends_on: Vec<String>,
    },
    #[command(about = "List tasks")]
    List {
        #[arg(long = "status", short = 's', help = "Filter by status; repeatable")]
        statuses: Vec<String>,
        #[arg(long)]
        label: Option<String>,
        #[arg(long)]
        milestone: Option<String>,
        #[arg(long, help = "Only tasks that are ready to start")]
        ready: bool,
        #[arg(long, help = "Include completed and cancelled tasks")]
        all: bool,
    },
    #[command(about = "Show a task with dependencies, history and evidence")]
    Show { key: String },
    #[command(about = "Show the task the scheduler would pick next")]
    Next {
        #[arg(long)]
        milestone: Option<String>,
        #[arg(long)]
        label: Option<String>,
    },
    #[command(about = "Edit task fields")]
    Update {
        key: String,
        #[arg(long)]
        title: Option<String>,
        #[command(flatten)]
        fields: TaskFields,
    },
    #[command(about = "Manage task dependencies")]
    Dep {
        #[command(subcommand)]
        command: DependencyCommand,
    },
    #[command(about = "Mark a task as being worked on manually")]
    Start { key: String },
    #[command(about = "Complete a task; --verify runs the project's verification gates first")]
    Done {
        key: String,
        #[arg(long)]
        verify: bool,
        #[arg(long)]
        note: Option<String>,
    },
    #[command(about = "Mark a task as blocked")]
    Block {
        key: String,
        #[arg(long, short = 'r')]
        reason: String,
    },
    #[command(about = "Return a blocked, failed, cancelled or completed task to pending")]
    Reopen { key: String },
    #[command(about = "Cancel a task")]
    Cancel { key: String },
    #[command(about = "Show dependency order and the critical path")]
    Graph,
}

#[derive(Debug, Subcommand)]
pub enum DependencyCommand {
    #[command(about = "Make TASK depend on DEPENDS_ON")]
    Add { task: String, depends_on: String },
    #[command(about = "Remove a dependency")]
    Remove { task: String, depends_on: String },
}

#[derive(Debug, Subcommand)]
pub enum FeatureCommand {
    #[command(about = "Add a feature")]
    Add {
        title: String,
        #[arg(long, short = 'd')]
        description: Option<String>,
        #[arg(long, default_value = "planned")]
        maturity: String,
        #[arg(long)]
        milestone: Option<String>,
    },
    #[command(about = "List features with their maturity")]
    List,
    #[command(about = "Show a feature, its tasks and evidence")]
    Show { key: String },
    #[command(about = "Change maturity and record the evidence behind it")]
    Set {
        key: String,
        maturity: String,
        #[arg(
            long,
            short = 'e',
            help = "What supports this state (file, command, observation)"
        )]
        evidence: String,
        #[arg(
            long,
            default_value = "manual",
            help = "documentation, source, accessible, manual or verification"
        )]
        kind: String,
        #[arg(
            long,
            help = "Verification record id (required for verified and production_ready)"
        )]
        verification: Option<i64>,
    },
}

#[derive(Debug, Subcommand)]
pub enum MilestoneCommand {
    #[command(about = "Add a milestone")]
    Add {
        title: String,
        #[arg(long, short = 'd')]
        description: Option<String>,
        #[arg(long, help = "Short key such as M1 or PHASE-2")]
        key: Option<String>,
    },
    #[command(about = "List milestones with progress")]
    List,
}

#[derive(Debug, Subcommand)]
pub enum PromptCommand {
    #[command(about = "Import a prompt file, creating a new version when its content changed")]
    Import {
        file: PathBuf,
        #[arg(long)]
        name: Option<String>,
        #[arg(long, default_value = "general")]
        category: String,
        #[arg(long, help = "Store as a reusable prompt available to every project")]
        global: bool,
        #[arg(long)]
        note: Option<String>,
    },
    #[command(about = "List prompts")]
    List,
    #[command(about = "Print a prompt version")]
    Show {
        name: String,
        #[arg(
            long = "rev",
            id = "prompt_version",
            value_name = "VERSION",
            help = "Prompt version (defaults to the latest)"
        )]
        version: Option<i64>,
    },
    #[command(about = "Compare two versions of a prompt")]
    Diff { name: String, from: i64, to: i64 },
}
