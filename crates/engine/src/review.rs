use std::fmt::Write as _;

use agent_runner_core::{Project, Task};
use serde::Deserialize;

pub const REVIEW_FENCE: &str = "agent-runner-review";
const MAX_DIFF_CHARS: usize = 60_000;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Verdict {
    Approve,
    ChangesRequested,
}

#[derive(Debug, Clone)]
pub struct Review {
    pub verdict: Verdict,
    pub summary: String,
    pub findings: Vec<String>,
}

#[derive(Deserialize)]
struct RawReview {
    verdict: String,
    #[serde(default)]
    summary: Option<String>,
    #[serde(default)]
    findings: Vec<serde_json::Value>,
}

pub fn build_review_prompt(
    project: &Project,
    task: &Task,
    diff: &str,
    verification: &str,
) -> String {
    let mut out = String::new();
    let _ = writeln!(
        out,
        "You are reviewing a change to the project \"{}\" before Agent Runner marks a task as done. Do not modify any files; only read and report.\n",
        project.name
    );
    let _ = writeln!(out, "## Task {}: {}\n", task.key, task.title);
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
    let _ = writeln!(out, "## Verification\n\n{verification}\n");
    let shown: String = diff.chars().take(MAX_DIFF_CHARS).collect();
    let _ = writeln!(
        out,
        "## Changes since the task started\n\n```diff\n{shown}\n```"
    );
    if diff.chars().count() > MAX_DIFF_CHARS {
        let _ = writeln!(
            out,
            "\nThe diff was cut at {MAX_DIFF_CHARS} characters; read the files in the repository for the rest."
        );
    }
    let _ = writeln!(
        out,
        "\n## What to check\n\nDoes the change meet every acceptance criterion? Look for bugs, missing cases, tests that don't actually test the behavior, weakened or skipped tests, and changes outside the task's scope. Request changes only for problems that should block this task; mention smaller suggestions as findings with an approval.\n"
    );
    let _ = writeln!(
        out,
        "End with exactly one fenced block:\n\n```{REVIEW_FENCE}\n{{\"verdict\": \"approve\" | \"changes_requested\", \"summary\": \"one or two sentences\", \"findings\": [\"specific problem with file and line\"]}}\n```"
    );
    out
}

pub fn parse_review(message: Option<&str>) -> Option<Review> {
    let message = message?;
    let marker = format!("```{REVIEW_FENCE}");
    let start = message.rfind(&marker)? + marker.len();
    let rest = &message[start..];
    let body = &rest[..rest.find("```")?];
    let raw: RawReview = serde_json::from_str(body.trim()).ok()?;
    let verdict = match raw.verdict.trim().to_ascii_lowercase().as_str() {
        "approve" | "approved" | "accept" | "lgtm" => Verdict::Approve,
        "changes_requested" | "request_changes" | "changes" | "reject" => Verdict::ChangesRequested,
        _ => return None,
    };
    let findings = raw
        .findings
        .into_iter()
        .filter_map(|item| match item {
            serde_json::Value::String(text) => Some(text),
            serde_json::Value::Object(map) => map
                .get("message")
                .or_else(|| map.get("title"))
                .and_then(|v| v.as_str())
                .map(str::to_string),
            _ => None,
        })
        .filter(|text| !text.trim().is_empty())
        .take(20)
        .collect();
    Some(Review {
        verdict,
        summary: raw
            .summary
            .unwrap_or_default()
            .chars()
            .take(1_000)
            .collect(),
        findings,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_verdicts_and_findings() {
        let approve = parse_review(Some(
            "Looks fine.\n```agent-runner-review\n{\"verdict\":\"approve\",\"summary\":\"Meets the criteria\",\"findings\":[\"Consider a doc comment\"]}\n```",
        ))
        .expect("review");
        assert_eq!(approve.verdict, Verdict::Approve);
        assert_eq!(approve.findings, vec!["Consider a doc comment"]);
        let changes = parse_review(Some(
            "```agent-runner-review\n{\"verdict\":\"changes_requested\",\"findings\":[{\"message\":\"src/a.rs:3 ignores errors\"}]}\n```",
        ))
        .expect("review");
        assert_eq!(changes.verdict, Verdict::ChangesRequested);
        assert_eq!(changes.findings, vec!["src/a.rs:3 ignores errors"]);
        assert!(parse_review(Some("no block")).is_none());
        assert!(
            parse_review(Some("```agent-runner-review\n{\"verdict\":\"maybe\"}\n```")).is_none()
        );
    }
}
