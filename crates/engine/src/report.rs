use serde::{Deserialize, Serialize};

pub const RESULT_FENCE: &str = "agent-runner-result";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ReportedStatus {
    Completed,
    Partial,
    Blocked,
    Failed,
    Unknown,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AgentReport {
    pub status: ReportedStatus,
    #[serde(default)]
    pub summary: Option<String>,
    #[serde(default)]
    pub blocker: Option<String>,
    #[serde(default)]
    pub follow_up: Vec<String>,
    #[serde(skip)]
    pub well_formed: bool,
}

impl AgentReport {
    pub fn unknown(summary: Option<String>) -> Self {
        AgentReport {
            status: ReportedStatus::Unknown,
            summary,
            blocker: None,
            follow_up: Vec::new(),
            well_formed: false,
        }
    }
}

#[derive(Deserialize)]
struct RawReport {
    status: String,
    #[serde(default)]
    summary: Option<String>,
    #[serde(default)]
    blocker: Option<String>,
    #[serde(default, alias = "follow_up_tasks")]
    follow_up: Vec<serde_json::Value>,
}

fn last_block(message: &str) -> Option<&str> {
    let start_marker = format!("```{RESULT_FENCE}");
    let start = message.rfind(&start_marker)?;
    let body_start = start + start_marker.len();
    let rest = &message[body_start..];
    let end = rest.find("```")?;
    Some(rest[..end].trim())
}

fn fallback_summary(message: &str) -> Option<String> {
    let text: String = message
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty() && !line.starts_with("```"))
        .take(6)
        .collect::<Vec<_>>()
        .join(" ");
    (!text.is_empty()).then(|| text.chars().take(400).collect())
}

pub fn parse_report(message: Option<&str>) -> AgentReport {
    let Some(message) = message else {
        return AgentReport::unknown(None);
    };
    let Some(block) = last_block(message) else {
        return AgentReport::unknown(fallback_summary(message));
    };
    let Ok(raw) = serde_json::from_str::<RawReport>(block) else {
        return AgentReport::unknown(fallback_summary(message));
    };
    let status = match raw.status.trim().to_ascii_lowercase().as_str() {
        "completed" | "complete" | "done" | "success" => ReportedStatus::Completed,
        "partial" | "in_progress" | "in-progress" | "incomplete" | "continue" | "progress" => {
            ReportedStatus::Partial
        }
        "blocked" | "needs_input" | "needs-input" | "waiting" => ReportedStatus::Blocked,
        "failed" | "failure" | "error" => ReportedStatus::Failed,
        _ => ReportedStatus::Unknown,
    };
    let follow_up = raw
        .follow_up
        .into_iter()
        .filter_map(|item| match item {
            serde_json::Value::String(text) => Some(text),
            serde_json::Value::Object(map) => map
                .get("title")
                .and_then(|t| t.as_str())
                .map(str::to_string),
            _ => None,
        })
        .filter(|title| !title.trim().is_empty())
        .take(10)
        .collect();
    AgentReport {
        status,
        summary: raw.summary.map(|s| s.chars().take(1_000).collect()),
        blocker: raw.blocker.map(|s| s.chars().take(1_000).collect()),
        follow_up,
        well_formed: status != ReportedStatus::Unknown,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_the_last_result_block() {
        let message = "Work done.\n```agent-runner-result\n{\"status\":\"blocked\"}\n```\nFinal:\n```agent-runner-result\n{\"status\":\"completed\",\"summary\":\"Added parser\",\"follow_up\":[\"Add docs\",{\"title\":\"Benchmark\"}]}\n```";
        let report = parse_report(Some(message));
        assert_eq!(report.status, ReportedStatus::Completed);
        assert_eq!(report.summary.as_deref(), Some("Added parser"));
        assert_eq!(
            report.follow_up,
            vec!["Add docs".to_string(), "Benchmark".to_string()]
        );
        assert!(report.well_formed);
    }

    #[test]
    fn malformed_or_missing_blocks_are_unknown_claims() {
        assert_eq!(
            parse_report(Some("I finished everything!")).status,
            ReportedStatus::Unknown
        );
        assert_eq!(
            parse_report(Some("```agent-runner-result\nnot json\n```")).status,
            ReportedStatus::Unknown
        );
        assert_eq!(parse_report(None).status, ReportedStatus::Unknown);
        let blocked = parse_report(Some(
            "```agent-runner-result\n{\"status\":\"needs_input\",\"blocker\":\"API key\"}\n```",
        ));
        assert_eq!(blocked.status, ReportedStatus::Blocked);
        let partial = parse_report(Some(
            "```agent-runner-result
{\"status\":\"partial\",\"summary\":\"Parser done; codegen remains\"}
```",
        ));
        assert_eq!(partial.status, ReportedStatus::Partial);
        assert!(partial.well_formed);
        assert_eq!(blocked.blocker.as_deref(), Some("API key"));
    }
}
