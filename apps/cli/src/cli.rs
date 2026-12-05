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
        #[arg(long, help = "Overwrite an existing project configuration")]
        force: bool,
        #[arg(
            long,
            help = "Write the configuration to .agent-runner/project.toml in the repository instead of Agent Runner's config directory"
        )]
        in_repo: bool,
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
    #[command(about = "Start an autonomous run over the project's actionable tasks")]
    Start(StartArgs),
    #[command(about = "Show runs, current work and progress")]
    Status {
        #[arg(long, help = "Every registered project")]
        all: bool,
        #[arg(long, help = "One line per project")]
        compact: bool,
    },
    #[command(about = "Stop a run after cancelling the current agent session")]
    Stop { run: Option<String> },
    #[command(about = "Pause a run after the current task finishes")]
    Pause { run: Option<String> },
    #[command(about = "Resume a paused, waiting or interrupted run")]
    Resume {
        run: Option<String>,
        #[arg(long)]
        detach: bool,
    },
    #[command(about = "Inspect runs")]
    Run {
        #[command(subcommand)]
        command: RunCommand,
    },
    #[command(about = "Inspect coding agent providers")]
    Provider {
        #[command(subcommand)]
        command: ProviderCommand,
    },
    #[command(about = "Inspect agent sessions")]
    Session {
        #[command(subcommand)]
        command: SessionCommand,
    },
    #[command(
        about = "Import specifications, prompts and checklists into tasks (preview unless --apply)"
    )]
    Plan {
        #[arg(
            long,
            help = "Markdown/text file or directory (GUIDE, roadmap, checklists)"
        )]
        import: Option<PathBuf>,
        #[arg(
            long,
            help = "Prompt or specification file; also stored as a versioned prompt"
        )]
        prompt: Option<PathBuf>,
        #[arg(
            long,
            help = "Let this provider decompose unstructured text (read-only session)"
        )]
        agent: Option<String>,
        #[arg(long, help = "Create the previewed items")]
        apply: bool,
    },
    #[command(
        about = "Audit the project with an agent and propose a backlog (prints the prompt without --agent)"
    )]
    Bootstrap {
        #[arg(long, help = "Provider to run the read-only bootstrap session")]
        agent: Option<String>,
        #[arg(long, help = "Create the proposed backlog after previewing")]
        apply: bool,
    },
    #[command(about = "Model Context Protocol server for coding agents")]
    Mcp {
        #[command(subcommand)]
        command: McpCommand,
    },
    #[command(about = "Connect Agent Runner to Claude Code or Codex")]
    Integration {
        #[command(subcommand)]
        command: IntegrationCommand,
    },
    #[command(
        hide = true,
        about = "Handle a coding agent lifecycle hook (reads JSON on stdin)"
    )]
    Hook { provider: String },
    #[command(about = "Read-only GitHub data through the authenticated gh CLI")]
    Github {
        #[command(subcommand)]
        command: GithubCommand,
    },
    #[command(about = "Local git repositories of the project")]
    Repo {
        #[command(subcommand)]
        command: RepoCommand,
    },
    #[command(about = "Serve the optional local dashboard on 127.0.0.1")]
    Dashboard {
        #[arg(long)]
        port: Option<u16>,
        #[arg(long, help = "Print the address without opening a browser")]
        no_open: bool,
    },
    #[command(about = "Record and search the project's native memory")]
    Memory {
        #[command(subcommand)]
        command: MemoryCommand,
    },
    #[command(about = "Progressive context retrieval for agents and humans")]
    Context {
        #[command(subcommand)]
        command: ContextCommand,
    },
    #[command(about = "Manage the background daemon that resumes waiting runs")]
    Daemon {
        #[command(subcommand)]
        command: DaemonCommand,
    },
    #[command(about = "Implement a feature as a single tracked task")]
    Build(ModeArgs),
    #[command(about = "Fix a bug: reproduce, find the root cause, add a regression test")]
    Fix(ModeArgs),
    #[command(about = "Design work: --mode audit, redesign, implement or validate")]
    Design {
        #[command(flatten)]
        args: ModeArgs,
        #[arg(long, default_value = "implement")]
        mode: String,
    },
    #[command(about = "Improve an area with focused, measurable changes")]
    Improve(ModeArgs),
    #[command(about = "Small refinements without changing behavior")]
    Polish(ModeArgs),
    #[command(about = "Behavior-preserving refactoring")]
    Refactor(ModeArgs),
    #[command(about = "Measured performance work")]
    Optimize(ModeArgs),
    #[command(about = "Add or strengthen tests")]
    Test(ModeArgs),
    #[command(about = "Review code without changing it and propose follow-up tasks")]
    Review(ModeArgs),
    #[command(about = "Audit a concern without changing code and propose follow-up tasks")]
    Audit(ModeArgs),
    #[command(about = "Research a question and record conclusions")]
    Research(ModeArgs),
    #[command(
        about = "Have an agent use the product as a simulated user and report what goes wrong"
    )]
    Simulate {
        #[command(flatten)]
        args: ModeArgs,
        #[arg(
            long,
            default_value = "someone using the product for the first time",
            help = "Who the simulated user is and what they are trying to do"
        )]
        persona: String,
    },
    #[command(about = "Maintenance pass: dependencies, warnings, flaky tests and stale docs")]
    Maintain(ModeArgs),
    #[command(about = "List, show and run workflows, including custom ones from project.toml")]
    Workflow {
        #[command(subcommand)]
        command: WorkflowCommand,
    },
    #[command(
        about = "First-run setup: check tools, pick a default agent, connect integrations (preview without --yes)"
    )]
    Setup {
        #[arg(long, help = "Agent to use when --provider is not given")]
        provider: Option<String>,
        #[arg(
            long = "integration",
            help = "Install the integration for claude or codex; repeatable"
        )]
        integrations: Vec<String>,
        #[arg(long, help = "Start the daemon automatically at login")]
        daemon: bool,
        #[arg(long)]
        yes: bool,
    },
    #[command(
        about = "Create a new project: folder, git repository, registration and optional backlog"
    )]
    New {
        path: PathBuf,
        #[arg(long)]
        name: Option<String>,
        #[arg(long, help = "Import this specification as the initial backlog")]
        spec: Option<PathBuf>,
        #[arg(long, help = "Organization level: lightweight, structured or full")]
        level: Option<String>,
    },
    #[command(about = "Rescan registered workspaces and refresh every project")]
    Scan,
    #[command(about = "Summarize the project: stack, verification, backlog, runs and usage")]
    Analyze,
    #[command(about = "Draft release notes from completed tasks and commits since the last tag")]
    Release {
        #[arg(
            long,
            help = "Tag or commit to start from (defaults to the latest tag)"
        )]
        since: Option<String>,
        #[arg(
            value_name = "VERSION",
            help = "Version these notes are for, such as 0.2.0"
        )]
        release_version: Option<String>,
        #[arg(long, help = "Write the notes to this file")]
        output: Option<PathBuf>,
        #[arg(
            long,
            requires = "release_version",
            help = "Create a local annotated tag for VERSION (needs --yes; never pushed)"
        )]
        tag: bool,
        #[arg(long)]
        yes: bool,
    },
    #[command(about = "Show or write an Agent Runner section for AGENTS.md and CLAUDE.md")]
    Instructions {
        #[arg(long, help = "Write the section into the instruction files")]
        write: bool,
    },
    #[command(about = "Generate shell completion scripts")]
    Completions {
        #[arg(value_enum)]
        shell: Shell,
    },
}

#[derive(Debug, Subcommand)]
pub enum WorkflowCommand {
    #[command(about = "List built-in and project workflows")]
    List,
    #[command(about = "Show a workflow's instructions")]
    Show { name: String },
    #[command(about = "Run a workflow on a request")]
    Run {
        name: String,
        #[command(flatten)]
        args: ModeArgs,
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
    #[command(about = "Show where the project's configuration is stored and what it contains")]
    Config {
        #[arg(
            long,
            help = "Open the configuration in $VISUAL, $EDITOR or Notepad, creating it if needed"
        )]
        edit: bool,
        #[arg(
            long,
            conflicts_with = "edit",
            help = "Move an approved .agent-runner/project.toml out of the repository into Agent Runner's config directory"
        )]
        move_out: bool,
    },
    #[command(
        about = "Show the commands in a repository's .agent-runner/project.toml and approve them with --yes"
    )]
    Trust {
        #[arg(long, help = "Record the current file content as trusted")]
        yes: bool,
        #[arg(long, help = "Revoke trust instead", conflicts_with = "yes")]
        revoke: bool,
    },
    #[command(
        about = "Archive a project: hide it from lists and stop it from starting runs, keeping all its data"
    )]
    Archive { project: String },
    #[command(about = "Restore an archived project")]
    Restore { project: String },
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
    #[command(about = "Change a milestone's title or description")]
    Edit {
        key: String,
        #[arg(long)]
        title: Option<String>,
        #[arg(long, short = 'd', help = "New description; an empty value removes it")]
        description: Option<String>,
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

#[derive(Debug, Args, Clone)]
pub struct ExecutionArgs {
    #[arg(
        long,
        help = "Agent provider (claude, codex or a configured command provider)"
    )]
    pub provider: Option<String>,
    #[arg(
        long = "run-mode",
        help = "native, task or managed: how much the run adds to the prompt and how strictly it checks the result"
    )]
    pub run_mode: Option<String>,
    #[arg(long, help = "Run in the background and return immediately")]
    pub detach: bool,
    #[arg(long, help = "Minutes before a single agent session is stopped")]
    pub session_timeout: Option<u32>,
    #[arg(
        long,
        help = "Do not wait in the foreground for usage limits; park the run for the daemon instead"
    )]
    pub no_wait: bool,
}

#[derive(Debug, Args)]
pub struct StartArgs {
    #[command(flatten)]
    pub execution: ExecutionArgs,
    #[arg(
        long = "task",
        short = 't',
        help = "Restrict the run to these task keys; repeatable"
    )]
    pub tasks: Vec<String>,
    #[arg(long)]
    pub milestone: Option<String>,
    #[arg(
        long = "label",
        help = "Restrict the run to tasks with this label; repeatable"
    )]
    pub labels: Vec<String>,
    #[arg(long, help = "Maximum agent sessions for this run")]
    pub max_iterations: Option<u32>,
    #[arg(long, help = "Stop after this many completed tasks")]
    pub max_tasks: Option<u32>,
    #[arg(long, help = "Stop after this many minutes")]
    pub max_minutes: Option<u32>,
    #[arg(
        long,
        help = "Allow switching to configured fallback providers when this one is limited"
    )]
    pub fallback: bool,
    #[arg(
        long,
        conflicts_with = "detach",
        help = "Queue the run for the daemon instead of starting it now"
    )]
    pub queue: bool,
    #[arg(
        long,
        help = "Work in Agent Runner's own git worktree and commit verified tasks to a branch named after the repository's conventions"
    )]
    pub isolate: bool,
    #[arg(
        long,
        value_name = "NAME",
        help = "Branch that receives verified work from an isolated run (implies --isolate; created from HEAD if missing)"
    )]
    pub branch: Option<String>,
    #[arg(
        long,
        value_name = "N",
        conflicts_with = "queue",
        value_parser = clap::value_parser!(u32).range(1..=8),
        help = "Start N isolated runs in the background that work on independent tasks at the same time"
    )]
    pub parallel: Option<u32>,
}

#[derive(Debug, Args)]
pub struct ModeArgs {
    #[arg(help = "What you want done, in plain language")]
    pub request: String,
    #[command(flatten)]
    pub execution: ExecutionArgs,
    #[arg(long, default_value = "high")]
    pub priority: String,
    #[arg(long, help = "Only create the task; do not start an agent")]
    pub no_run: bool,
    #[arg(
        long = "accept",
        short = 'a',
        help = "Acceptance criterion; repeatable"
    )]
    pub acceptance: Vec<String>,
}

#[derive(Debug, Subcommand)]
pub enum RunCommand {
    #[command(about = "List runs")]
    List {
        #[arg(long, help = "Include runs from every project")]
        all: bool,
        #[arg(long, default_value_t = 20)]
        limit: usize,
    },
    #[command(about = "Show a run and its recent events")]
    Show { id: String },
    #[command(hide = true)]
    Execute { id: String },
}

#[derive(Debug, Subcommand)]
pub enum ProviderCommand {
    #[command(about = "List providers with installation, authentication and capability status")]
    List,
    #[command(about = "Check one provider in detail")]
    Doctor { name: String },
}

#[derive(Debug, Subcommand)]
pub enum SessionCommand {
    #[command(about = "List agent sessions")]
    List {
        #[arg(long, help = "Include sessions from every project")]
        all: bool,
        #[arg(long, default_value_t = 20)]
        limit: usize,
    },
    #[command(about = "Show a session with usage, changes and outcome")]
    Show { id: String },
    #[command(about = "Show the changes a session made to the working tree")]
    Diff {
        id: String,
        #[arg(
            long,
            help = "Only list changed files with added and removed line counts"
        )]
        stat: bool,
    },
    #[command(about = "Print the recorded output of a session")]
    Log {
        id: String,
        #[arg(long, help = "Only the last N lines")]
        tail: Option<usize>,
    },
}

#[derive(Debug, Subcommand)]
pub enum DaemonCommand {
    #[command(about = "Run the daemon in the foreground")]
    Run {
        #[arg(long, help = "Perform a single maintenance pass and exit")]
        once: bool,
    },
    #[command(about = "Start the daemon in the background")]
    Start,
    #[command(about = "Stop the background daemon")]
    Stop,
    #[command(about = "Show whether the daemon is running")]
    Status,
    #[command(about = "Start the daemon automatically at login (preview without --yes)")]
    Install {
        #[arg(long)]
        yes: bool,
    },
    #[command(about = "Remove automatic startup (preview without --yes)")]
    Uninstall {
        #[arg(long)]
        yes: bool,
    },
}

#[derive(Debug, Subcommand)]
pub enum MemoryCommand {
    #[command(about = "Record a memory (decision, procedure, failure, research note...)")]
    Add {
        title: String,
        #[arg(long, short = 'b')]
        body: String,
        #[arg(
            long,
            short = 'k',
            default_value = "semantic",
            help = "working, episodic, semantic, procedural, architectural, failure, research or project"
        )]
        kind: String,
        #[arg(long = "tag", help = "Repeatable")]
        tags: Vec<String>,
        #[arg(long)]
        task: Option<String>,
        #[arg(long, help = "Where this knowledge comes from (file, URL, discussion)")]
        source: Option<String>,
    },
    #[command(about = "Full-text search over this project's memories")]
    Search {
        query: String,
        #[arg(long, short = 'k', help = "Restrict to a kind; repeatable")]
        kind: Vec<String>,
        #[arg(long, default_value_t = 10)]
        limit: usize,
    },
    #[command(about = "List recent memories")]
    List {
        #[arg(long, short = 'k')]
        kind: Vec<String>,
        #[arg(long, default_value_t = 30)]
        limit: usize,
    },
    #[command(about = "Show a memory with its provenance")]
    Show { id: i64 },
    #[command(about = "Delete a memory permanently")]
    Forget { id: i64 },
    #[command(about = "Mark a memory as stale (or current again with --clear)")]
    Stale {
        id: i64,
        #[arg(long)]
        clear: bool,
    },
    #[command(about = "Mark old working and episodic memories as stale")]
    Prune {
        #[arg(long, default_value_t = 90)]
        older_than_days: u32,
        #[arg(long, short = 'k')]
        kind: Vec<String>,
    },
    #[command(about = "Export this project's memories as JSON")]
    Export {
        #[arg(long, short = 'o')]
        output: Option<PathBuf>,
    },
}

#[derive(Debug, Subcommand)]
pub enum ContextCommand {
    #[command(about = "Show the context packet an agent would receive for a task")]
    Show {
        task: Option<String>,
        #[arg(long, default_value_t = 6000)]
        budget: usize,
        #[arg(
            long,
            value_parser = ["minimal", "standard"],
            help = "Context level; defaults to the project's or runs.context"
        )]
        level: Option<String>,
        #[arg(
            long,
            help = "Provider whose own instruction loading to account for; defaults to default_provider"
        )]
        provider: Option<String>,
    },
    #[command(
        about = "Show which instruction files a provider reads on its own and what Agent Runner adds"
    )]
    Instructions {
        #[arg(long, help = "Provider to check; defaults to default_provider")]
        provider: Option<String>,
    },
    #[command(about = "Search memories, documents and tasks; returns references to expand")]
    Search {
        query: String,
        #[arg(long, default_value_t = 8)]
        limit: usize,
    },
    #[command(
        about = "Expand a reference such as memory:12, doc:README.md, task:AR-3 or checkpoint:4"
    )]
    Get { reference: String },
    #[command(about = "Summarize the project's current state for a new session")]
    Handoff,
}

#[derive(Debug, Subcommand)]
pub enum McpCommand {
    #[command(about = "Serve the MCP tools over stdio (used by coding agents)")]
    Serve,
}

#[derive(Debug, Subcommand)]
pub enum IntegrationCommand {
    #[command(about = "Register Agent Runner with a coding agent (preview without --yes)")]
    Install {
        provider: String,
        #[arg(long)]
        yes: bool,
        #[arg(long, help = "Do not add Claude Code session hooks")]
        no_hooks: bool,
    },
    #[command(about = "Remove what install added (preview without --yes)")]
    Uninstall {
        provider: String,
        #[arg(long)]
        yes: bool,
        #[arg(long, hide = true)]
        no_hooks: bool,
    },
    #[command(about = "Show which integrations are installed")]
    List,
    #[command(about = "Check integrations in detail")]
    Doctor,
}

#[derive(Debug, Subcommand)]
pub enum GithubCommand {
    #[command(about = "Show the linked repository, gh authentication and cache age")]
    Status,
    #[command(
        about = "Fetch repository metadata, issues, pull requests, runs, releases and milestones"
    )]
    Sync,
    #[command(about = "Repository metadata")]
    Repo {
        #[arg(long)]
        refresh: bool,
    },
    #[command(about = "Issues (cached for 15 minutes)")]
    Issues {
        #[arg(long)]
        refresh: bool,
    },
    #[command(about = "Pull requests")]
    Prs {
        #[arg(long)]
        refresh: bool,
    },
    #[command(about = "GitHub Actions workflow runs")]
    Runs {
        #[arg(long)]
        refresh: bool,
    },
    #[command(about = "Releases")]
    Releases {
        #[arg(long)]
        refresh: bool,
    },
    #[command(about = "Milestones")]
    Milestones {
        #[arg(long)]
        refresh: bool,
    },
}

#[derive(Debug, Subcommand)]
pub enum RepoCommand {
    #[command(about = "Branch, ahead/behind, changes and conflicts for each repository")]
    Status,
    #[command(about = "Recent commits")]
    Log {
        #[arg(long, default_value_t = 20)]
        limit: usize,
    },
    #[command(about = "Branches, worktrees and tags")]
    Branches,
}
