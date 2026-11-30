use agent_runner_core::{EvidenceKind, FeatureMaturity};
use agent_runner_store::{NewFeature, TaskFilter};
use serde_json::json;

use crate::app::App;
use crate::cli::FeatureCommand;
use crate::error::CliResult;
use crate::output::{relative_time, table};

pub fn run(app: &mut App, command: FeatureCommand) -> CliResult {
    let project = app.project()?;
    match command {
        FeatureCommand::Add {
            title,
            description,
            maturity,
            milestone,
        } => {
            let maturity = maturity.parse::<FeatureMaturity>()?;
            let milestone_id = match milestone {
                Some(key) => Some(app.store()?.milestone_by_key(project.id, &key)?.id),
                None => None,
            };
            let feature = app.store()?.create_feature(
                project.id,
                &NewFeature {
                    title,
                    description,
                    maturity,
                    milestone_id,
                    source_ref: None,
                },
            )?;
            app.out.emit(&feature, |style| {
                format!("{} {} {}", style.green("Added"), feature.key, feature.title)
            });
        }
        FeatureCommand::List => {
            let features = app.store()?.list_features(project.id)?;
            let tasks = app
                .store()?
                .list_tasks(project.id, &TaskFilter::default())?;
            app.out.emit(&features, |style| {
                if features.is_empty() {
                    return "No features recorded. Add one with `agent-runner feature add <title>`.".to_string();
                }
                let rows: Vec<Vec<String>> = features
                    .iter()
                    .map(|feature| {
                        let linked: Vec<_> = tasks.iter().filter(|t| t.feature_id == Some(feature.id)).collect();
                        let done = linked.iter().filter(|t| t.status == agent_runner_core::TaskStatus::Completed).count();
                        vec![
                            feature.key.clone(),
                            style.status(feature.maturity.as_str()),
                            feature.title.clone(),
                            format!("{done}/{}", linked.len()),
                            relative_time(feature.updated_at),
                        ]
                    })
                    .collect();
                table(&["key", "maturity", "title", "tasks", "updated"], &rows, style)
            });
        }
        FeatureCommand::Show { key } => {
            let feature = app.store()?.feature_by_key(project.id, &key)?;
            let evidence = app.store()?.feature_evidence(feature.id)?;
            let tasks = app.store()?.list_tasks(
                project.id,
                &TaskFilter {
                    feature_id: Some(feature.id),
                    ..TaskFilter::default()
                },
            )?;
            app.out.emit(
                &json!({ "feature": feature, "evidence": evidence, "tasks": tasks }),
                |style| {
                    let mut lines = vec![
                        format!(
                            "{} {}",
                            style.bold(&feature.key),
                            style.bold(&feature.title)
                        ),
                        style.status(feature.maturity.as_str()),
                    ];
                    if let Some(description) = &feature.description {
                        lines.push(format!("\n{description}"));
                    }
                    if !tasks.is_empty() {
                        lines.push(format!("\n{}", style.bold("Tasks")));
                        for task in &tasks {
                            lines.push(format!(
                                "  {} {} {}",
                                task.key,
                                task.title,
                                style.dim(&format!("[{}]", task.status))
                            ));
                        }
                    }
                    if !evidence.is_empty() {
                        lines.push(format!("\n{}", style.bold("Evidence")));
                        for item in &evidence {
                            let link = item
                                .verification_id
                                .map(|id| format!(" (verification #{id})"))
                                .unwrap_or_default();
                            lines.push(format!(
                                "  {} {:<22} {:<13} {}{link}",
                                style.dim(&item.created_at.format("%Y-%m-%d").to_string()),
                                item.maturity.to_string(),
                                item.kind.to_string(),
                                item.detail
                            ));
                        }
                    }
                    lines.join("\n")
                },
            );
        }
        FeatureCommand::Set {
            key,
            maturity,
            evidence,
            kind,
            verification,
        } => {
            let maturity = maturity.parse::<FeatureMaturity>()?;
            let kind = kind.parse::<EvidenceKind>()?;
            let feature = app.store()?.feature_by_key(project.id, &key)?;
            let updated = app.store()?.set_feature_maturity(
                feature.id,
                maturity,
                kind,
                &evidence,
                verification,
            )?;
            app.out.emit(&updated, |style| {
                format!(
                    "{} is now {}",
                    updated.key,
                    style.status(updated.maturity.as_str())
                )
            });
        }
    }
    Ok(())
}
