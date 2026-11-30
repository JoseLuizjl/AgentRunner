use agent_runner_providers::{NOT_YET_VALIDATED, ProbeReport, SupportLevel, probe, provider_names};
use serde_json::json;

use crate::app::App;
use crate::cli::ProviderCommand;
use crate::error::{CliError, CliResult};
use crate::output::{Style, table};

fn auth_label(report: &ProbeReport, style: &Style) -> String {
    match report.authenticated {
        Some(true) => style.green("signed in"),
        Some(false) => style.red("signed out"),
        None if report.installed => style.dim("unknown"),
        None => String::new(),
    }
}

pub fn run(app: &mut App, command: ProviderCommand) -> CliResult {
    match command {
        ProviderCommand::List => {
            let mut reports = Vec::new();
            for name in provider_names(&app.config) {
                match probe(&name, &app.config) {
                    Ok(report) => reports.push(report),
                    Err(error) => app.out.progress(&format!("{name}: {error}")),
                }
            }
            let planned: Vec<serde_json::Value> = NOT_YET_VALIDATED
                .iter()
                .filter(|(id, _)| !reports.iter().any(|report| report.id == *id))
                .map(|(id, name)| json!({ "id": id, "display_name": name, "support": "not_validated", "installed": agent_runner_process::find_executable(id).is_some() }))
                .collect();
            app.out.emit(&json!({ "providers": reports, "not_validated": planned }), |style| {
                let rows: Vec<Vec<String>> = reports
                    .iter()
                    .map(|report| {
                        vec![
                            report.id.clone(),
                            report.display_name.clone(),
                            if report.installed { style.green("installed") } else { style.dim("missing") },
                            report.version.clone().unwrap_or_default(),
                            auth_label(report, style),
                            match report.support {
                                SupportLevel::Supported => "built-in".into(),
                                SupportLevel::Custom => "command".into(),
                            },
                        ]
                    })
                    .collect();
                let mut text = table(&["id", "provider", "status", "version", "auth", "integration"], &rows, style);
                if !planned.is_empty() {
                    let names: Vec<String> = planned
                        .iter()
                        .map(|p| {
                            let installed = if p["installed"].as_bool().unwrap_or(false) { " (installed)" } else { "" };
                            format!("{}{installed}", p["display_name"].as_str().unwrap_or(""))
                        })
                        .collect();
                    text.push_str(&format!(
                        "\n\n{} {}\n{}",
                        style.dim("Not yet validated:"),
                        names.join(", "),
                        style.dim("Use them today as command providers: [providers.<name>] kind = \"command\" in config.toml.")
                    ));
                }
                text
            });
            Ok(())
        }
        ProviderCommand::Doctor { name } => {
            let report = probe(&name, &app.config)
                .map_err(|error| CliError::not_found(error.to_string()))?;
            app.out.emit(&report, |style| {
                let mut lines = vec![format!(
                    "{} {}",
                    style.bold(&report.display_name),
                    style.dim(&format!("({})", report.id))
                )];
                lines.push(format!(
                    "{:<16} {}",
                    "executable",
                    report
                        .program
                        .clone()
                        .unwrap_or_else(|| style.red("not found"))
                ));
                if let Some(version) = &report.version {
                    lines.push(format!("{:<16} {version}", "version"));
                }
                let auth = match (&report.authenticated, &report.auth_detail) {
                    (Some(true), Some(detail)) => {
                        format!("{} ({detail})", style.green("signed in"))
                    }
                    (Some(true), None) => style.green("signed in"),
                    (Some(false), _) => {
                        style.red("signed out; sign in with the provider's own CLI")
                    }
                    (None, _) => style.dim("not reported by this provider"),
                };
                lines.push(format!("{:<16} {auth}", "authentication"));
                lines.push(String::new());
                for (capability, available) in report.capabilities.entries() {
                    let mark = if available {
                        style.green("yes")
                    } else {
                        style.dim("no ")
                    };
                    lines.push(format!("  {mark}  {capability}"));
                }
                lines.join("\n")
            });
            if !report.installed {
                return Err(CliError::unavailable(format!(
                    "{} is not installed",
                    report.display_name
                )));
            }
            Ok(())
        }
    }
}
