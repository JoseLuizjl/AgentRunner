mod analyze;
mod context;
pub mod daemon;
mod dashboard;
mod data;
mod doctor;
mod export;
mod feature;
mod github;
mod hook;
mod init;
mod instructions;
mod integration;
mod mcp;
mod memory;
mod milestone;
mod new_project;
mod plan;
mod project;
mod prompt;
mod provider;
mod release;
mod repo;
pub mod run;
mod scan;
mod session;
mod setup;
mod task;
mod workflow;
mod workspace;

use agent_runner_engine::workflows::Mode;
use clap::CommandFactory;

use crate::app::App;
use crate::cli::{Cli, Command, McpCommand};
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
            in_repo,
        } => init::run(app, path, name, level, force, in_repo),
        Command::Task { command } => task::run(app, command),
        Command::Feature { command } => feature::run(app, command),
        Command::Milestone { command } => milestone::run(app, command),
        Command::Prompt { command } => prompt::run(app, command),
        Command::Export { dir } => export::run(app, dir),
        Command::Start(args) => run::start(app, args),
        Command::Status { all, compact } => run::status(app, all, compact),
        Command::Stop { run: reference } => run::stop(app, reference),
        Command::Pause { run: reference } => run::pause(app, reference),
        Command::Resume {
            run: reference,
            detach,
        } => run::resume(app, reference, detach),
        Command::Run { command } => run::run_command(app, command),
        Command::Provider { command } => provider::run(app, command),
        Command::Session { command } => session::run(app, command),
        Command::Daemon { command } => daemon::run_command(app, command),
        Command::Plan {
            import,
            prompt,
            agent,
            apply,
        } => plan::run(app, import, prompt, agent, apply),
        Command::Bootstrap { agent, apply } => plan::bootstrap(app, agent, apply),
        Command::Mcp {
            command: McpCommand::Serve,
        } => mcp::serve(app),
        Command::Integration { command } => integration::run(app, command),
        Command::Hook { provider } => hook::run(app, &provider),
        Command::Github { command } => github::run(app, command),
        Command::Repo { command } => repo::run(app, command),
        Command::Dashboard { port, no_open } => dashboard::run(app, port, no_open),
        Command::Memory { command } => memory::run(app, command),
        Command::Context { command } => context::run(app, command),
        Command::Build(args) => run::mode(app, Mode::Build, args, None),
        Command::Fix(args) => run::mode(app, Mode::Fix, args, None),
        Command::Design { args, mode } => run::mode(app, Mode::Design, args, Some(mode)),
        Command::Improve(args) => run::mode(app, Mode::Improve, args, None),
        Command::Polish(args) => run::mode(app, Mode::Polish, args, None),
        Command::Refactor(args) => run::mode(app, Mode::Refactor, args, None),
        Command::Optimize(args) => run::mode(app, Mode::Optimize, args, None),
        Command::Test(args) => run::mode(app, Mode::Test, args, None),
        Command::Review(args) => run::mode(app, Mode::Review, args, None),
        Command::Audit(args) => run::mode(app, Mode::Audit, args, None),
        Command::Research(args) => run::mode(app, Mode::Research, args, None),
        Command::Simulate { args, persona } => run::single_request(
            app,
            run::RequestKind {
                name: Mode::Simulate.name().to_string(),
                kind: Mode::Simulate.task_kind(),
                changes_code: false,
                instructions: format!(
                    "{}\n\nPersona: {persona}",
                    Mode::Simulate.instructions(None)
                ),
            },
            args,
        ),
        Command::Maintain(args) => run::mode(app, Mode::Maintain, args, None),
        Command::Workflow { command } => workflow::run(app, command),
        Command::Setup {
            provider,
            integrations,
            daemon,
            yes,
        } => setup::run(app, provider, integrations, daemon, yes),
        Command::New {
            path,
            name,
            spec,
            level,
        } => new_project::run(app, path, name, spec, level),
        Command::Scan => scan::run(app),
        Command::Analyze => analyze::run(app),
        Command::Release {
            since,
            release_version,
            output,
            tag,
            yes,
        } => release::run(app, since, release_version, output, tag, yes),
        Command::Instructions { write } => instructions::run(app, write),
        Command::Completions { shell } => {
            let mut command = Cli::command();
            clap_complete::generate(shell, &mut command, "agent-runner", &mut std::io::stdout());
            Ok(())
        }
    }
}
