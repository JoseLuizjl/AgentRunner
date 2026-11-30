use serde_json::json;

use crate::app::App;
use crate::cli::PromptCommand;
use crate::error::{CliError, CliResult};
use crate::output::{relative_time, table};

fn line_diff(old: &str, new: &str) -> Vec<String> {
    let old_lines: Vec<&str> = old.lines().collect();
    let new_lines: Vec<&str> = new.lines().collect();
    let (n, m) = (old_lines.len(), new_lines.len());
    let mut lcs = vec![vec![0u32; m + 1]; n + 1];
    for i in (0..n).rev() {
        for j in (0..m).rev() {
            lcs[i][j] = if old_lines[i] == new_lines[j] {
                lcs[i + 1][j + 1] + 1
            } else {
                lcs[i + 1][j].max(lcs[i][j + 1])
            };
        }
    }
    let (mut i, mut j) = (0, 0);
    let mut output = Vec::new();
    while i < n && j < m {
        if old_lines[i] == new_lines[j] {
            i += 1;
            j += 1;
        } else if lcs[i + 1][j] >= lcs[i][j + 1] {
            output.push(format!("- {}", old_lines[i]));
            i += 1;
        } else {
            output.push(format!("+ {}", new_lines[j]));
            j += 1;
        }
    }
    output.extend(old_lines[i..].iter().map(|line| format!("- {line}")));
    output.extend(new_lines[j..].iter().map(|line| format!("+ {line}")));
    output
}

pub fn run(app: &mut App, command: PromptCommand) -> CliResult {
    match command {
        PromptCommand::Import {
            file,
            name,
            category,
            global,
            note,
        } => {
            let body = std::fs::read_to_string(&file).map_err(|error| {
                CliError::not_found(format!("cannot read {}: {error}", file.display()))
            })?;
            let name = name.unwrap_or_else(|| {
                file.file_stem()
                    .map(|stem| stem.to_string_lossy().to_string())
                    .unwrap_or_else(|| "prompt".into())
            });
            let project_id = if global {
                None
            } else {
                Some(app.project()?.id)
            };
            let source = file.to_string_lossy().to_string();
            let (summary, version) = app.store()?.import_prompt(
                project_id,
                &name,
                &category,
                &body,
                Some(&source),
                note.as_deref(),
            )?;
            app.out.emit(
                &json!({ "prompt": summary, "created_version": version }),
                |style| match version {
                    Some(version) => format!(
                        "{} {} v{version} ({} characters)",
                        style.green("Imported"),
                        summary.name,
                        body.chars().count()
                    ),
                    None => format!(
                        "{} is unchanged (v{})",
                        summary.name, summary.latest_version
                    ),
                },
            );
        }
        PromptCommand::List => {
            let project_id = app.project().ok().map(|project| project.id);
            let prompts = app.store()?.list_prompts(project_id)?;
            app.out.emit(&prompts, |style| {
                if prompts.is_empty() {
                    return "No prompts stored. Import one with `agent-runner prompt import <file>`.".to_string();
                }
                let rows: Vec<Vec<String>> = prompts
                    .iter()
                    .map(|prompt| {
                        vec![
                            prompt.name.clone(),
                            prompt.category.clone(),
                            format!("v{}", prompt.latest_version),
                            if prompt.project_id.is_some() { "project".into() } else { "global".into() },
                            relative_time(prompt.created_at),
                        ]
                    })
                    .collect();
                table(&["name", "category", "latest", "scope", "created"], &rows, style)
            });
        }
        PromptCommand::Show { name, version } => {
            let project_id = app.project().ok().map(|project| project.id);
            let prompt = app.store()?.find_prompt(project_id, &name)?;
            let versions = app.store()?.prompt_versions(prompt.id)?;
            let selected = match version {
                Some(version) => versions.iter().find(|v| v.version == version),
                None => versions.last(),
            }
            .ok_or_else(|| {
                CliError::not_found(format!(
                    "{name} has no version {}",
                    version.unwrap_or_default()
                ))
            })?;
            if app.out.format == crate::output::Format::Json {
                app.out.emit(selected, |_| String::new());
            } else {
                print!("{}", selected.body);
                if !selected.body.ends_with('\n') {
                    println!();
                }
            }
        }
        PromptCommand::Diff { name, from, to } => {
            let project_id = app.project().ok().map(|project| project.id);
            let prompt = app.store()?.find_prompt(project_id, &name)?;
            let versions = app.store()?.prompt_versions(prompt.id)?;
            let find = |version: i64| {
                versions
                    .iter()
                    .find(|v| v.version == version)
                    .ok_or_else(|| CliError::not_found(format!("{name} has no version {version}")))
            };
            let (old, new) = (find(from)?, find(to)?);
            let diff = line_diff(&old.body, &new.body);
            app.out.emit(
                &json!({ "from": from, "to": to, "changes": diff }),
                |style| {
                    if diff.is_empty() {
                        return "No differences.".to_string();
                    }
                    diff.iter()
                        .map(|line| {
                            if line.starts_with('+') {
                                style.green(line)
                            } else {
                                style.red(line)
                            }
                        })
                        .collect::<Vec<_>>()
                        .join("\n")
                },
            );
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn diff_reports_added_and_removed_lines() {
        let diff = line_diff("a\nb\nc", "a\nc\nd");
        assert_eq!(diff, vec!["- b".to_string(), "+ d".to_string()]);
    }
}
