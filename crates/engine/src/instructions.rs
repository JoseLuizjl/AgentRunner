//! A project's instruction files, which of them the chosen provider reads on its own, and which
//! Agent Runner points the agent to in task prompts.

use std::collections::HashMap;
use std::io::Read;
use std::path::Path;

use agent_runner_config::ContextLevel;
use agent_runner_core::{DocumentKind, Project};
use agent_runner_providers::instructions::{
    InstructionFile, InstructionSettings, Loading, native_loading,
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

/// What a provider sees from a project's instruction files, and what Agent Runner adds.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct InstructionReport {
    pub provider: String,
    pub context: ContextLevel,
    pub files: Vec<InstructionEntry>,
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
    let prompt_pointer = match context {
        ContextLevel::Standard => prompt_pointer(&files).map(|(body, _)| body),
        ContextLevel::Minimal => None,
    };
    Ok(InstructionReport {
        provider: provider.provider.to_string(),
        context,
        files,
        user_files,
        prompt_pointer,
    })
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
