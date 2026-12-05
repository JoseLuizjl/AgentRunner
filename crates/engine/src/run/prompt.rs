use std::fmt::Write as _;

use agent_runner_config::VerificationCommand;
use agent_runner_core::{ExecutionMode, Project, Task};

use crate::context::ContextPacket;
use crate::report::RESULT_FENCE;

pub struct PromptInputs<'a> {
    pub mode: ExecutionMode,
    pub continuation: Option<&'a str>,
    pub project: &'a Project,
    pub task: &'a Task,
    pub packet: &'a ContextPacket,
    pub gates: &'a [VerificationCommand],
    pub workflow_instructions: Option<&'a str>,
    pub allow_commits: bool,
    pub attempt: u32,
}

pub fn build_task_prompt(inputs: &PromptInputs<'_>) -> String {
    if inputs.mode == ExecutionMode::Native {
        return build_native_prompt(inputs);
    }
    let task = inputs.task;
    let mut out = String::new();
    let _ = writeln!(
        out,
        "Agent Runner started this session for one task in \"{}\". Work the way you normally would in this repository; its own instructions and conventions apply.\n",
        inputs.project.name
    );
    let _ = writeln!(out, "## Task {}: {}\n", task.key, task.title);
    if inputs.attempt > 1 {
        let _ = writeln!(
            out,
            "This is attempt {} of {}.\n",
            inputs.attempt, task.max_attempts
        );
    }
    if let Some(continuation) = inputs.continuation {
        let _ = writeln!(
            out,
            "### Continuing earlier work\n\n{}",
            continuation.trim()
        );
        out.push('\n');
    }
    if let Some(description) = &task.description {
        let _ = writeln!(out, "{}\n", description.trim());
    }
    if !task.acceptance_criteria.is_empty() {
        let _ = writeln!(out, "### Acceptance criteria\n");
        for criterion in &task.acceptance_criteria {
            let _ = writeln!(out, "- {criterion}");
        }
        out.push('\n');
    }
    if let Some(instructions) = inputs.workflow_instructions {
        let _ = writeln!(out, "### Workflow\n\n{}\n", instructions.trim());
    }
    if !inputs.packet.sections.is_empty() {
        let _ = writeln!(out, "## Context\n\n{}", inputs.packet.render());
    }
    let _ = writeln!(out, "## Checks\n");
    if inputs.gates.is_empty() {
        let _ = writeln!(
            out,
            "No automated verification commands are configured. Agent Runner will inspect the repository changes you make; describe how you verified your work in the summary.\n"
        );
    } else {
        let _ = writeln!(
            out,
            "After the session, Agent Runner runs these commands itself, outside your sandbox (they are skipped when only documentation changed):\n"
        );
        for gate in inputs.gates {
            let optional = if gate.required {
                ""
            } else {
                " (informational)"
            };
            let _ = writeln!(out, "- {}: `{}`{optional}", gate.name, gate.run);
        }
        let _ = writeln!(
            out,
            "\nCheck your work the way you normally would. If a check fails only because of your environment (missing credentials, no network, a sandbox restriction), don't report the task blocked for that; mention it in the summary.\n"
        );
    }
    let _ = writeln!(out, "## Rules\n");
    let _ = writeln!(
        out,
        "- Work only on this task; other tasks are scheduled separately."
    );
    let _ = writeln!(
        out,
        "- Do not weaken, skip or delete tests, checks or acceptance criteria to make verification pass."
    );
    let _ = writeln!(
        out,
        "- Leave unrelated files and existing uncommitted changes untouched."
    );
    if inputs.allow_commits {
        let _ = writeln!(
            out,
            "- You may commit your changes with a descriptive Conventional Commit message; do not push."
        );
    } else {
        let _ = writeln!(
            out,
            "- Do not commit, push or open pull requests; Agent Runner handles version control."
        );
    }
    let _ = writeln!(
        out,
        "- If the task itself needs a human decision, credentials or access you do not have, stop and report it as blocked."
    );
    let _ = writeln!(out, "\n## Final report\n");
    let _ = writeln!(
        out,
        "End your final message with exactly one fenced block in this format:\n"
    );
    let _ = writeln!(out, "```{RESULT_FENCE}");
    let _ = writeln!(
        out,
        "{{\"status\": \"completed\" | \"partial\" | \"blocked\" | \"failed\", \"summary\": \"what you changed and how you checked it\", \"blocker\": \"required when blocked\", \"follow_up\": [\"optional new task titles\"]}}"
    );
    let _ = writeln!(out, "```");
    let _ = writeln!(
        out,
        "\nUse \"partial\" when you made progress but can't finish in this session; Agent Runner continues in a new session from the current state of the repository."
    );
    out
}

/// The objective and what the agent needs to pick up earlier work, nothing about how to work.
/// The version-control line and the result block stay because Agent Runner depends on them.
fn build_native_prompt(inputs: &PromptInputs<'_>) -> String {
    let task = inputs.task;
    let mut out = format!("{}\n\n", task.title.trim());
    if let Some(description) = &task.description {
        let _ = writeln!(out, "{}\n", description.trim());
    }
    if !task.acceptance_criteria.is_empty() {
        let _ = writeln!(out, "Done when:\n");
        for criterion in &task.acceptance_criteria {
            let _ = writeln!(out, "- {criterion}");
        }
        out.push('\n');
    }
    if let Some(instructions) = inputs.workflow_instructions {
        let _ = writeln!(out, "{}\n", instructions.trim());
    }
    if let Some(continuation) = inputs.continuation {
        let _ = writeln!(
            out,
            "An earlier session already worked on this.\n\n{}\n",
            continuation.trim()
        );
    }
    if !inputs.packet.sections.is_empty() {
        let _ = writeln!(out, "{}", inputs.packet.render());
    }
    if !inputs.allow_commits {
        let _ = writeln!(
            out,
            "Don't commit or push; Agent Runner records the changes.\n"
        );
    }
    let _ = writeln!(
        out,
        "End your final message with this block, so Agent Runner knows how it went (\"partial\" continues in a new session):\n"
    );
    let _ = writeln!(out, "```{RESULT_FENCE}");
    let _ = writeln!(
        out,
        "{{\"status\": \"completed\" | \"partial\" | \"blocked\" | \"failed\", \"summary\": \"...\", \"blocker\": \"required when blocked\"}}"
    );
    let _ = writeln!(out, "```");
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::context::ContextPacket;

    #[test]
    fn prompt_contains_task_gates_and_protocol() {
        let now = chrono::Utc::now();
        let project = Project {
            id: 1,
            slug: "demo".into(),
            key: "DEM".into(),
            name: "Demo".into(),
            root_path: "/demo".into(),
            workspace_id: None,
            description: None,
            profiles: vec![],
            stack: vec![],
            org_level: agent_runner_core::OrganizationLevel::Lightweight,
            mode: agent_runner_core::OperatingMode::Autonomous,
            state: agent_runner_core::ProjectState::Active,
            created_at: now,
            updated_at: now,
            last_scanned_at: None,
        };
        let task = Task {
            id: 1,
            project_id: 1,
            key: "DEM-1".into(),
            title: "Add login".into(),
            description: Some("Users log in with email.".into()),
            kind: agent_runner_core::TaskKind::Feature,
            priority: agent_runner_core::Priority::High,
            status: agent_runner_core::TaskStatus::Running,
            feature_id: None,
            milestone_id: None,
            parent_id: None,
            labels: vec![],
            acceptance_criteria: vec!["Login form validates email".into()],
            source_refs: vec![],
            attempts: 1,
            max_attempts: 3,
            continuations: 0,
            not_before: None,
            blocked_reason: None,
            blocker_kind: None,
            lease_owner: None,
            lease_expires_at: None,
            completion_source: None,
            position: 1,
            created_at: now,
            updated_at: now,
            completed_at: None,
        };
        let packet = ContextPacket {
            budget_tokens: 100,
            total_tokens: 0,
            sections: vec![],
            omitted: vec![],
        };
        let gates = vec![VerificationCommand {
            name: "test".into(),
            run: "cargo test".into(),
            timeout_minutes: 5,
            required: true,
        }];
        let prompt = build_task_prompt(&PromptInputs {
            mode: ExecutionMode::Task,
            continuation: Some("Earlier session stopped after adding the form."),
            project: &project,
            task: &task,
            packet: &packet,
            gates: &gates,
            workflow_instructions: None,
            allow_commits: false,
            attempt: 2,
        });
        assert!(prompt.contains("Task DEM-1: Add login"));
        assert!(prompt.contains("attempt 2 of 3"));
        assert!(prompt.contains("`cargo test`"));
        assert!(prompt.contains("```agent-runner-result"));
        assert!(prompt.contains("Do not commit"));
        assert!(prompt.contains("Continuing earlier work"));
        assert!(prompt.contains("\"partial\""));

        let native = build_task_prompt(&PromptInputs {
            mode: ExecutionMode::Native,
            continuation: Some("Earlier session stopped after adding the form."),
            project: &project,
            task: &task,
            packet: &packet,
            gates: &gates,
            workflow_instructions: None,
            allow_commits: false,
            attempt: 2,
        });
        assert!(native.starts_with("Add login\n"));
        assert!(native.contains("Login form validates email"));
        assert!(native.contains("Earlier session stopped"));
        assert!(native.contains("```agent-runner-result"));
        assert!(native.contains("Don't commit"));
        for added in [
            "## Rules",
            "cargo test",
            "Agent Runner started",
            "attempt 2",
        ] {
            assert!(!native.contains(added), "native prompt contains {added}");
        }
    }
}
