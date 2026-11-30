use std::collections::VecDeque;
use std::path::{Path, PathBuf};

pub const DEFAULT_EXCLUSIONS: &[&str] = &[
    ".git",
    ".hg",
    ".svn",
    "node_modules",
    "target",
    "dist",
    "build",
    "out",
    "vendor",
    ".venv",
    "venv",
    "__pycache__",
    ".mypy_cache",
    ".pytest_cache",
    ".tox",
    ".next",
    ".nuxt",
    ".svelte-kit",
    ".turbo",
    ".cache",
    ".parcel-cache",
    "coverage",
    ".gradle",
    ".idea",
    ".vs",
    "Pods",
    "DerivedData",
    "Library",
    "Temp",
    "obj",
    "bin",
    ".dart_tool",
    ".terraform",
    ".agent-runner-cache",
    "$RECYCLE.BIN",
    "System Volume Information",
];

#[derive(Debug, Clone)]
pub struct WalkOptions {
    pub max_depth: u32,
    pub exclusions: Vec<String>,
    pub max_entries: usize,
}

impl Default for WalkOptions {
    fn default() -> Self {
        WalkOptions {
            max_depth: 4,
            exclusions: Vec::new(),
            max_entries: 200_000,
        }
    }
}

impl WalkOptions {
    pub fn is_excluded(&self, name: &str) -> bool {
        DEFAULT_EXCLUSIONS.contains(&name)
            || self
                .exclusions
                .iter()
                .any(|pattern| matches_pattern(pattern, name))
    }
}

fn matches_pattern(pattern: &str, name: &str) -> bool {
    match (pattern.strip_prefix('*'), pattern.strip_suffix('*')) {
        (Some(suffix), _) => name.ends_with(suffix),
        (_, Some(prefix)) => name.starts_with(prefix),
        _ => pattern.eq_ignore_ascii_case(name),
    }
}

#[derive(Debug, Clone)]
pub struct WalkIssue {
    pub path: PathBuf,
    pub reason: String,
}

pub struct DirEntryInfo {
    pub path: PathBuf,
    pub depth: u32,
}

pub fn walk_dirs(
    root: &Path,
    options: &WalkOptions,
    mut visit: impl FnMut(&DirEntryInfo) -> bool,
) -> Vec<WalkIssue> {
    let mut issues = Vec::new();
    let mut queue = VecDeque::from([(root.to_path_buf(), 0u32)]);
    let mut visited = 0usize;
    while let Some((directory, depth)) = queue.pop_front() {
        visited += 1;
        if visited > options.max_entries {
            issues.push(WalkIssue {
                path: directory,
                reason: format!("stopped after {} directories", options.max_entries),
            });
            break;
        }
        let descend = visit(&DirEntryInfo {
            path: directory.clone(),
            depth,
        });
        if !descend || depth >= options.max_depth {
            continue;
        }
        let entries = match std::fs::read_dir(&directory) {
            Ok(entries) => entries,
            Err(error) => {
                issues.push(WalkIssue {
                    path: directory,
                    reason: error.to_string(),
                });
                continue;
            }
        };
        let mut children = Vec::new();
        for entry in entries.flatten() {
            let Ok(file_type) = entry.file_type() else {
                continue;
            };
            if file_type.is_symlink() || !file_type.is_dir() {
                continue;
            }
            let name = entry.file_name().to_string_lossy().to_string();
            if options.is_excluded(&name) {
                continue;
            }
            children.push(entry.path());
        }
        children.sort();
        queue.extend(children.into_iter().map(|child| (child, depth + 1)));
    }
    issues
}

pub fn list_files(directory: &Path) -> Vec<PathBuf> {
    let Ok(entries) = std::fs::read_dir(directory) else {
        return Vec::new();
    };
    let mut files: Vec<PathBuf> = entries
        .flatten()
        .filter(|entry| {
            entry
                .file_type()
                .map(|kind| kind.is_file())
                .unwrap_or(false)
        })
        .map(|entry| entry.path())
        .collect();
    files.sort();
    files
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn skips_excluded_and_respects_depth() {
        let dir = tempfile::tempdir().expect("tempdir");
        for path in ["a/b/c/d", "node_modules/pkg", "custom-skip/x"] {
            std::fs::create_dir_all(dir.path().join(path)).expect("mkdir");
        }
        let options = WalkOptions {
            max_depth: 2,
            exclusions: vec!["custom-*".into()],
            ..WalkOptions::default()
        };
        let mut seen = Vec::new();
        walk_dirs(dir.path(), &options, |entry| {
            seen.push(
                entry
                    .path
                    .strip_prefix(dir.path())
                    .expect("relative")
                    .to_path_buf(),
            );
            true
        });
        assert!(
            seen.iter()
                .any(|path| path == Path::new("a").join("b").as_path())
        );
        assert!(!seen.iter().any(|path| path.starts_with("a/b/c")));
        assert!(!seen.iter().any(|path| path.starts_with("node_modules")));
        assert!(!seen.iter().any(|path| path.starts_with("custom-skip")));
    }
}
