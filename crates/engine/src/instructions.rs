//! A project's instruction files, which of them the chosen provider reads on its own, and which
//! Agent Runner points the agent to in task prompts.

use std::collections::HashMap;
use std::io::Read;
use std::path::Path;

use agent_runner_config::ContextLevel;
use agent_runner_core::{DocumentKind, Project};
use agent_runner_providers::instructions::{
    InstructionFile, InstructionSettings, Loading, native_loading, native_skill_loading,
};
use agent_runner_store::Store;
use serde::Serialize;

use crate::EngineResult;

/// The provider a session runs with and the user settings that change what it loads.
#[derive(Debug, Clone, Copy)]
pub struct ProviderInstructions<'a> {
    pub provider: &'a str,
    pub settings: &'a InstructionSettings,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct InstructionEntry {
    pub path: String,
    pub size_bytes: u64,
    pub loading: Loading,
    pub reason: String,
    /// An earlier instruction file with exactly the same content.
    pub same_as: Option<String>,
    /// Named in task prompts at the standard context level, because the provider won't read it.
    pub pointed_to: bool,
}

const IMPORT_SCAN_BYTES: u64 = 256 * 1024;

pub fn instruction_entries(
    store: &Store,
    project: &Project,
    provider: ProviderInstructions<'_>,
) -> EngineResult<Vec<InstructionEntry>> {
    let documents = store.list_documents(project.id, Some(DocumentKind::Instructions))?;
    let root = Path::new(&project.root_path);
    let files: Vec<InstructionFile> = documents
        .iter()
        .map(|document| InstructionFile {
            path: document.path.clone(),
            size_bytes: document.size_bytes,
            imports: claude_imports(root, &document.path),
        })
        .collect();
    let states = native_loading(provider.provider, &files, provider.settings);
    let mut first_with: HashMap<&str, &str> = HashMap::new();
    Ok(documents
        .iter()
        .zip(states)
        .map(|(document, state)| {
            let same_as = match first_with.get(document.content_hash.as_str()) {
                Some(first) => Some((*first).to_string()),
                None => {
                    first_with.insert(&document.content_hash, &document.path);
                    None
                }
            };
            // A copy of a file the agent already reads adds nothing.
            let pointed_to = state.loading.needs_pointer() && same_as.is_none();
            InstructionEntry {
                path: document.path.clone(),
                size_bytes: document.size_bytes,
                loading: state.loading,
                reason: state.reason,
                same_as,
                pointed_to,
            }
        })
        .collect())
}

/// Project-relative targets of `@path` imports in a Claude Code instruction file. Imports inside
/// code blocks and code spans don't count, and home or absolute paths are outside the project.
fn claude_imports(root: &Path, path: &str) -> Vec<String> {
    let name = path.rsplit('/').next().unwrap_or(path);
    if !matches!(name, "CLAUDE.md" | "CLAUDE.local.md") {
        return Vec::new();
    }
    let mut text = String::new();
    let Ok(file) = std::fs::File::open(root.join(path)) else {
        return Vec::new();
    };
    if file
        .take(IMPORT_SCAN_BYTES)
        .read_to_string(&mut text)
        .is_err()
    {
        return Vec::new();
    }
    let base = path.rsplit_once('/').map_or("", |(dir, _)| dir);
    let mut imports = Vec::new();
    let mut in_code = false;
    for line in text.lines() {
        if line.trim_start().starts_with("```") {
            in_code = !in_code;
            continue;
        }
        if in_code {
            continue;
        }
        for word in line.split_whitespace() {
            let Some(target) = word.strip_prefix('@') else {
                continue;
            };
            let target = target.trim_end_matches([',', ';', ':', ')']);
            if target.is_empty()
                || target.starts_with('~')
                || target.starts_with('/')
                || target.contains(':')
            {
                continue;
            }
            if let Some(resolved) = resolve(base, target) {
                imports.push(resolved);
            }
        }
    }
    imports
}

fn resolve(base: &str, target: &str) -> Option<String> {
    let mut parts: Vec<&str> = base.split('/').filter(|part| !part.is_empty()).collect();
    for part in target.split(['/', '\\']) {
        match part {
            "" | "." => {}
            ".." => {
                parts.pop()?;
            }
            other => parts.push(other),
        }
    }
    Some(parts.join("/"))
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct SkillEntry {
    pub path: String,
    pub title: Option<String>,
    pub loading: Loading,
    pub reason: String,
}

/// A folder whose AGENTS.md and CLAUDE.md say different things, so Codex and Claude Code get
/// different instructions there. Agent Runner doesn't judge which one is right.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct InstructionDifference {
    /// Project-relative, empty for the root.
    pub directory: String,
    pub files: Vec<String>,
}

/// What a provider sees from a project's instruction files, and what Agent Runner adds.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct InstructionReport {
    pub provider: String,
    pub context: ContextLevel,
    pub files: Vec<InstructionEntry>,
    pub skills: Vec<SkillEntry>,
    /// CONTRIBUTING files. No supported provider reads them on its own.
    pub contributing: Vec<String>,
    pub differences: Vec<InstructionDifference>,
    /// User-level files the provider reads in every project.
    pub user_files: Vec<String>,
    /// The text Agent Runner adds to task prompts about instruction files, if any.
    pub prompt_pointer: Option<String>,
}

pub fn instruction_report(
    store: &Store,
    project: &Project,
    provider: ProviderInstructions<'_>,
    context: ContextLevel,
    user_files: Vec<String>,
) -> EngineResult<InstructionReport> {
    let files = instruction_entries(store, project, provider)?;
    let skills = store
        .list_documents(project.id, Some(DocumentKind::Skill))?
        .into_iter()
        .map(|document| {
            let state = native_skill_loading(provider.provider, &document.path);
            SkillEntry {
                path: document.path,
                title: document.title,
                loading: state.loading,
                reason: state.reason,
            }
        })
        .collect();
    let contributing = store
        .list_documents(project.id, Some(DocumentKind::Contributing))?
        .into_iter()
        .map(|document| document.path)
        .collect();
    let differences = instruction_differences(store, project)?;
    let prompt_pointer = match context {
        ContextLevel::Standard => prompt_pointer(&files).map(|(body, _)| body),
        ContextLevel::Minimal => None,
    };
    Ok(InstructionReport {
        provider: provider.provider.to_string(),
        context,
        files,
        skills,
        contributing,
        differences,
        user_files,
        prompt_pointer,
    })
}

/// Folders where AGENTS.md and CLAUDE.md differ, unless CLAUDE.md imports the AGENTS.md.
fn instruction_differences(
    store: &Store,
    project: &Project,
) -> EngineResult<Vec<InstructionDifference>> {
    let root = Path::new(&project.root_path);
    let mut by_directory: std::collections::BTreeMap<String, (Vec<_>, Vec<_>)> =
        std::collections::BTreeMap::new();
    for document in store.list_documents(project.id, Some(DocumentKind::Instructions))? {
        let (dir, name) = document
            .path
            .rsplit_once('/')
            .unwrap_or(("", &document.path));
        let directory = if dir == ".claude" {
            ""
        } else {
            dir.strip_suffix("/.claude").unwrap_or(dir)
        }
        .to_string();
        let entry = by_directory.entry(directory).or_default();
        match name {
            "AGENTS.md" => entry.0.push(document),
            "CLAUDE.md" => entry.1.push(document),
            _ => {}
        }
    }
    let mut differences = Vec::new();
    for (directory, (agents, claude)) in by_directory {
        for agents_file in &agents {
            for claude_file in &claude {
                let imported = claude_imports(root, &claude_file.path).contains(&agents_file.path);
                if agents_file.content_hash != claude_file.content_hash && !imported {
                    differences.push(InstructionDifference {
                        directory: directory.clone(),
                        files: vec![agents_file.path.clone(), claude_file.path.clone()],
                    });
                }
            }
        }
    }
    Ok(differences)
}

/// The "Project instructions" section of a task prompt, if there is anything to point to.
pub fn prompt_pointer(entries: &[InstructionEntry]) -> Option<(String, Vec<String>)> {
    let paths: Vec<String> = entries
        .iter()
        .filter(|entry| entry.pointed_to)
        .map(|entry| entry.path.clone())
        .collect();
    if paths.is_empty() {
        return None;
    }
    let body = format!(
        "Instruction files in this repository that your tool doesn't read on its own: {}. Read the ones that apply to the files you change.",
        paths.join(", ")
    );
    Some((body, paths))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reports_skills_contributing_and_differing_instructions() {
        let dir = tempfile::tempdir().expect("tempdir");
        let files = [
            ("AGENTS.md", "Run cargo test."),
            ("CLAUDE.md", "Run npm test."),
            ("web/AGENTS.md", "Use pnpm."),
            ("web/CLAUDE.md", "@AGENTS.md"),
            ("api/AGENTS.md", "Same text."),
            ("api/.claude/CLAUDE.md", "Same text."),
            ("CONTRIBUTING.md", "# Contributing"),
            (".claude/skills/deploy/SKILL.md", "# Deploy"),
            (".agents/skills/review/SKILL.md", "# Review"),
        ];
        for (path, text) in files {
            let file = dir.path().join(path);
            std::fs::create_dir_all(file.parent().expect("parent")).expect("mkdir");
            std::fs::write(file, text).expect("write");
        }
        let mut store = Store::open_in_memory().expect("store");
        let project = crate::registry::register_project(&mut store, dir.path(), None, None)
            .expect("register")
            .project;
        let settings = InstructionSettings::default();
        let report = |provider: &str| {
            instruction_report(
                &store,
                &project,
                ProviderInstructions {
                    provider,
                    settings: &settings,
                },
                ContextLevel::Standard,
                Vec::new(),
            )
            .expect("report")
        };
        let claude = report("claude");
        assert_eq!(
            claude.differences,
            vec![InstructionDifference {
                directory: String::new(),
                files: vec!["AGENTS.md".into(), "CLAUDE.md".into()],
            }],
            "imports and identical copies aren't differences"
        );
        assert_eq!(claude.contributing, vec!["CONTRIBUTING.md".to_string()]);
        let loading = |report: &InstructionReport| {
            report
                .skills
                .iter()
                .map(|skill| (skill.path.clone(), skill.loading))
                .collect::<Vec<_>>()
        };
        assert_eq!(
            loading(&claude),
            vec![
                (".agents/skills/review/SKILL.md".into(), Loading::NotLoaded),
                (".claude/skills/deploy/SKILL.md".into(), Loading::AtStart),
            ]
        );
        assert_eq!(
            loading(&report("codex")),
            vec![
                (".agents/skills/review/SKILL.md".into(), Loading::AtStart),
                (".claude/skills/deploy/SKILL.md".into(), Loading::NotLoaded),
            ]
        );
        assert!(
            claude
                .prompt_pointer
                .as_deref()
                .is_none_or(|text| !text.contains("SKILL.md")),
            "skills are reported, not added to prompts"
        );
    }

    #[test]
    fn imports_resolve_relative_to_the_importing_file() {
        let dir = tempfile::tempdir().expect("tempdir");
        std::fs::create_dir_all(dir.path().join("api")).expect("mkdir");
        std::fs::write(
            dir.path().join("api/CLAUDE.md"),
            "@../AGENTS.md\nSee @docs/style.md, and `@ignored.md`.\n```\n@also-ignored.md\n```\n@~/.claude/mine.md\n",
        )
        .expect("write");
        assert_eq!(
            claude_imports(dir.path(), "api/CLAUDE.md"),
            vec!["AGENTS.md".to_string(), "api/docs/style.md".to_string()]
        );
        assert!(claude_imports(dir.path(), "AGENTS.md").is_empty());
        assert_eq!(resolve("", "../outside.md"), None);
    }
}
