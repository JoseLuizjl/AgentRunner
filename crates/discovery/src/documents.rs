use std::path::{Path, PathBuf};

use agent_runner_core::text::content_hash;
use agent_runner_core::{DocumentKind, Trust};
use chrono::{DateTime, Utc};
use serde::Serialize;

use crate::walk::{WalkOptions, list_files, walk_dirs};

pub const MAX_INDEXED_BYTES: u64 = 512 * 1024;
const MAX_DOCUMENTS: usize = 2_000;

#[derive(Debug, Clone, Serialize)]
pub struct DiscoveredDocument {
    pub relative_path: String,
    pub absolute_path: PathBuf,
    pub kind: DocumentKind,
    pub trust: Trust,
    pub title: Option<String>,
    pub size_bytes: u64,
    pub content_hash: String,
    pub modified_at: Option<DateTime<Utc>>,
    #[serde(skip)]
    pub body: Option<String>,
}

fn is_instruction_file(name: &str, parent: &str) -> bool {
    matches!(
        name,
        "AGENTS.md"
            | "AGENTS.override.md"
            | "CLAUDE.md"
            | "CLAUDE.local.md"
            | "GEMINI.md"
            | ".cursorrules"
            | ".windsurfrules"
            | "copilot-instructions.md"
    ) || (parent == "rules" && name.ends_with(".mdc"))
}

pub fn classify(relative: &Path) -> Option<DocumentKind> {
    let name = relative.file_name()?.to_str()?;
    let lower = name.to_ascii_lowercase();
    let parent = relative
        .parent()
        .and_then(|parent| parent.file_name())
        .and_then(|name| name.to_str())
        .unwrap_or("");
    let components: Vec<String> = relative
        .components()
        .filter_map(|component| component.as_os_str().to_str())
        .map(str::to_ascii_lowercase)
        .collect();
    let within = |directory: &str| {
        components
            .iter()
            .rev()
            .skip(1)
            .any(|component| component == directory)
    };
    if is_instruction_file(name, parent)
        || (parent == "rules" && within(".claude") && lower.ends_with(".md"))
    {
        return Some(DocumentKind::Instructions);
    }
    let extension = relative
        .extension()
        .and_then(|ext| ext.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    if !matches!(
        extension.as_str(),
        "md" | "mdx" | "markdown" | "txt" | "pdf" | "rst" | "adoc"
    ) && !lower.starts_with("readme")
    {
        return None;
    }
    let stem = lower.split('.').next().unwrap_or("");
    let kind = if lower.starts_with("readme") {
        DocumentKind::Readme
    } else if lower == "skill.md" {
        DocumentKind::Skill
    } else if stem == "contributing" {
        DocumentKind::Contributing
    } else if stem.starts_with("architecture") || stem == "design" {
        DocumentKind::Architecture
    } else if within("adr") || within("adrs") || within("decisions") || stem.starts_with("adr-") {
        DocumentKind::Decision
    } else if stem.starts_with("roadmap")
        || stem == "todo"
        || stem == "plan"
        || stem.starts_with("milestones")
    {
        DocumentKind::Roadmap
    } else if stem.starts_with("changelog") || stem == "history" {
        DocumentKind::Changelog
    } else if stem.starts_with("prompt") || within("prompts") {
        DocumentKind::Prompt
    } else if stem.starts_with("spec")
        || stem.starts_with("requirements")
        || stem == "prd"
        || within("specs")
    {
        DocumentKind::Specification
    } else if within("guide") || stem == "guide" {
        DocumentKind::Guide
    } else if extension == "txt" && !within("docs") {
        return None;
    } else {
        DocumentKind::Document
    };
    Some(kind)
}

fn markdown_title(body: &str) -> Option<String> {
    body.lines()
        .map(str::trim)
        .find_map(|line| line.strip_prefix("# "))
        .map(|title| title.trim().to_string())
        .filter(|title| !title.is_empty())
}

pub fn read_document(
    root: &Path,
    absolute: &Path,
    kind: DocumentKind,
) -> Option<DiscoveredDocument> {
    let metadata = std::fs::symlink_metadata(absolute).ok()?;
    if !metadata.is_file() {
        return None;
    }
    let relative = absolute
        .strip_prefix(root)
        .ok()?
        .to_string_lossy()
        .replace('\\', "/");
    let modified_at = metadata.modified().ok().map(DateTime::<Utc>::from);
    let size = metadata.len();
    let is_pdf = absolute
        .extension()
        .is_some_and(|ext| ext.eq_ignore_ascii_case("pdf"));
    let (body, hash) = if is_pdf || size > MAX_INDEXED_BYTES {
        let stamp = modified_at
            .map(|time| time.timestamp_millis())
            .unwrap_or_default();
        (None, content_hash(&format!("{relative}:{size}:{stamp}")))
    } else {
        let text = std::fs::read_to_string(absolute).ok()?;
        let hash = content_hash(&text);
        (Some(text), hash)
    };
    let title = body.as_deref().and_then(markdown_title).or_else(|| {
        absolute
            .file_stem()
            .map(|stem| stem.to_string_lossy().to_string())
    });
    Some(DiscoveredDocument {
        relative_path: relative,
        absolute_path: absolute.to_path_buf(),
        kind,
        trust: Trust::Repository,
        title,
        size_bytes: size,
        content_hash: hash,
        modified_at,
        body,
    })
}

pub fn discover_documents(root: &Path, exclusions: &[String]) -> Vec<DiscoveredDocument> {
    let options = WalkOptions {
        max_depth: 5,
        exclusions: exclusions.to_vec(),
        max_entries: 20_000,
    };
    let mut documents = Vec::new();
    let mut candidates: Vec<PathBuf> = Vec::new();
    walk_dirs(root, &options, |entry| {
        candidates.extend(list_files(&entry.path));
        let github = entry.path.join(".github").join("copilot-instructions.md");
        if github.is_file() {
            candidates.push(github);
        }
        let cursor_rules = entry.path.join(".cursor").join("rules");
        if cursor_rules.is_dir() {
            candidates.extend(list_files(&cursor_rules));
        }
        let claude = entry.path.join(".claude");
        for name in ["CLAUDE.md", "AGENTS.md"] {
            if claude.join(name).is_file() {
                candidates.push(claude.join(name));
            }
        }
        if claude.join("rules").is_dir() {
            candidates.extend(list_files(&claude.join("rules")));
        }
        candidates.len() < MAX_DOCUMENTS * 20
    });
    candidates.sort();
    candidates.dedup();
    for path in candidates {
        if documents.len() >= MAX_DOCUMENTS {
            break;
        }
        let Ok(relative) = path.strip_prefix(root) else {
            continue;
        };
        if let Some(kind) = classify(relative)
            && let Some(document) = read_document(root, &path, kind)
        {
            documents.push(document);
        }
    }
    documents
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_claude_and_codex_skills() {
        let dir = tempfile::tempdir().expect("tempdir");
        let root = dir.path();
        for path in [
            ".claude/skills/deploy/SKILL.md",
            ".claude/skills/deep/nested/SKILL.md",
            ".agents/skills/review/SKILL.md",
            ".agents/skills/design/tokens/SKILL.md",
            "web/.claude/skills/storybook/SKILL.md",
        ] {
            let file = root.join(path);
            std::fs::create_dir_all(file.parent().expect("parent")).expect("mkdir");
            std::fs::write(file, "---\nname: x\n---\nBody").expect("write");
        }
        let mut found: Vec<(String, DocumentKind)> = discover_documents(root, &[])
            .into_iter()
            .map(|document| (document.relative_path, document.kind))
            .collect();
        found.sort();
        assert_eq!(
            found,
            vec![
                (
                    ".agents/skills/design/tokens/SKILL.md".into(),
                    DocumentKind::Skill
                ),
                (".agents/skills/review/SKILL.md".into(), DocumentKind::Skill),
                (
                    ".claude/skills/deep/nested/SKILL.md".into(),
                    DocumentKind::Skill
                ),
                (".claude/skills/deploy/SKILL.md".into(), DocumentKind::Skill),
                (
                    "web/.claude/skills/storybook/SKILL.md".into(),
                    DocumentKind::Skill
                ),
            ]
        );
    }

    #[test]
    fn classifies_common_documents() {
        let cases = [
            ("README.md", Some(DocumentKind::Readme)),
            ("AGENTS.md", Some(DocumentKind::Instructions)),
            ("sub/CLAUDE.md", Some(DocumentKind::Instructions)),
            (".cursor/rules/style.mdc", Some(DocumentKind::Instructions)),
            ("docs/adr/0001-store.md", Some(DocumentKind::Decision)),
            (".claude/rules/testing.md", Some(DocumentKind::Instructions)),
            ("docs/rules/naming.md", Some(DocumentKind::Document)),
            ("GUIDE/phase-1.md", Some(DocumentKind::Guide)),
            ("docs/ROADMAP.md", Some(DocumentKind::Roadmap)),
            ("prompts/build.md", Some(DocumentKind::Prompt)),
            ("docs/paper.pdf", Some(DocumentKind::Document)),
            ("src/main.rs", None),
            ("notes.txt", None),
        ];
        for (path, expected) in cases {
            assert_eq!(classify(Path::new(path)), expected, "{path}");
        }
    }

    #[test]
    fn discovers_documents_and_skips_dependencies() {
        let dir = tempfile::tempdir().expect("tempdir");
        let root = dir.path();
        std::fs::write(root.join("README.md"), "# Demo\n\nHello").expect("write");
        std::fs::create_dir_all(root.join("node_modules/pkg")).expect("mkdir");
        std::fs::write(root.join("node_modules/pkg/README.md"), "# Dep").expect("write");
        std::fs::create_dir_all(root.join(".github")).expect("mkdir");
        std::fs::write(root.join(".github/copilot-instructions.md"), "Use tabs").expect("write");
        std::fs::create_dir_all(root.join(".claude/rules")).expect("mkdir");
        std::fs::write(root.join(".claude/CLAUDE.md"), "Claude only").expect("write");
        std::fs::write(root.join(".claude/rules/testing.md"), "Run tests").expect("write");
        std::fs::write(root.join("AGENTS.override.md"), "Local").expect("write");
        let documents = discover_documents(root, &[]);
        let paths: Vec<&str> = documents
            .iter()
            .map(|doc| doc.relative_path.as_str())
            .collect();
        assert!(paths.contains(&"README.md"));
        assert!(paths.contains(&".github/copilot-instructions.md"));
        for instructions in [
            ".claude/CLAUDE.md",
            ".claude/rules/testing.md",
            "AGENTS.override.md",
        ] {
            let found = documents
                .iter()
                .find(|doc| doc.relative_path == instructions)
                .unwrap_or_else(|| panic!("{instructions} in {paths:?}"));
            assert_eq!(found.kind, DocumentKind::Instructions);
        }
        assert!(!paths.iter().any(|path| path.contains("node_modules")));
        let readme = documents
            .iter()
            .find(|doc| doc.relative_path == "README.md")
            .expect("readme");
        assert_eq!(readme.title.as_deref(), Some("Demo"));
    }
}
