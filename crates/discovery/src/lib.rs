mod documents;
mod gitmeta;
mod markers;
mod walk;

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use agent_runner_config::normalize_path;
use agent_runner_core::{ComponentKind, ProjectProfile};
use serde::Serialize;

pub use documents::{
    DiscoveredDocument, MAX_INDEXED_BYTES, classify, discover_documents, read_document,
};
pub use gitmeta::{GitLayout, layout as git_layout, origin_url, sanitize_remote};
pub use markers::{detect, has_strong_marker, readme_summary};
pub use walk::{DEFAULT_EXCLUSIONS, WalkIssue, WalkOptions};

#[derive(Debug, Clone, Serialize)]
pub struct DetectedComponent {
    pub path: PathBuf,
    pub relative_path: String,
    pub name: String,
    pub kind: ComponentKind,
    pub stack: Vec<String>,
    pub remote: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct DetectedProject {
    pub root: PathBuf,
    pub name: String,
    pub description: Option<String>,
    pub stack: Vec<String>,
    pub profiles: Vec<ProjectProfile>,
    pub remote: Option<String>,
    pub components: Vec<DetectedComponent>,
    #[serde(skip)]
    pub worktree_of: Option<PathBuf>,
}

#[derive(Debug, Clone, Serialize)]
pub struct ScanReport {
    pub root: PathBuf,
    pub projects: Vec<DetectedProject>,
    pub issues: Vec<(PathBuf, String)>,
}

fn display_name(path: &Path) -> String {
    path.file_name()
        .map(|name| name.to_string_lossy().to_string())
        .unwrap_or_else(|| path.to_string_lossy().to_string())
}

fn relative(root: &Path, path: &Path) -> String {
    path.strip_prefix(root)
        .map(|relative| relative.to_string_lossy().replace('\\', "/"))
        .unwrap_or_else(|_| path.to_string_lossy().to_string())
}

fn component_for(root: &Path, directory: &Path) -> DetectedComponent {
    let layout = git_layout(directory);
    let kind = match layout {
        GitLayout::Repository { .. } | GitLayout::Submodule { .. } => ComponentKind::Repository,
        GitLayout::Worktree { .. } => ComponentKind::Worktree,
        GitLayout::None => ComponentKind::Package,
    };
    let detection = detect(directory);
    DetectedComponent {
        path: directory.to_path_buf(),
        relative_path: relative(root, directory),
        name: display_name(directory),
        kind,
        stack: detection.stack.into_iter().collect(),
        remote: layout.config_dir().and_then(|dir| origin_url(&dir)),
    }
}

pub fn inspect_project(root: &Path, exclusions: &[String]) -> std::io::Result<DetectedProject> {
    let root = normalize_path(root)?;
    let detection = detect(&root);
    let layout = git_layout(&root);
    let worktree_of = match &layout {
        GitLayout::Worktree { main_root, .. } => main_root.clone(),
        _ => None,
    };
    let mut stack: BTreeSet<String> = detection.stack;
    let mut profiles: BTreeSet<ProjectProfile> = detection.profiles;
    let mut components = Vec::new();
    if layout != GitLayout::None {
        components.push(component_for(&root, &root));
    }
    let options = WalkOptions {
        max_depth: 3,
        exclusions: exclusions.to_vec(),
        max_entries: 20_000,
    };
    walk::walk_dirs(&root, &options, |entry| {
        if entry.depth == 0 {
            return true;
        }
        if has_strong_marker(&entry.path) {
            let component = component_for(&root, &entry.path);
            stack.extend(component.stack.iter().cloned());
            profiles.extend(detect(&entry.path).profiles);
            components.push(component);
            return components.len() < 200;
        }
        true
    });
    let description = readme_summary(&root).or(detection.manifest_description);
    let remote = layout.config_dir().and_then(|dir| origin_url(&dir));
    Ok(DetectedProject {
        name: display_name(&root),
        description,
        stack: stack.into_iter().collect(),
        profiles: profiles.into_iter().collect(),
        remote,
        components,
        worktree_of,
        root,
    })
}

pub fn scan_workspace(root: &Path, options: &WalkOptions) -> std::io::Result<ScanReport> {
    let root = normalize_path(root)?;
    let mut roots: Vec<PathBuf> = Vec::new();
    let issues = walk::walk_dirs(&root, options, |entry| {
        if has_strong_marker(&entry.path) || markers::has_documentation_marker(&entry.path) {
            roots.push(entry.path.clone());
            return false;
        }
        true
    });
    let mut projects = Vec::new();
    let mut report_issues: Vec<(PathBuf, String)> = issues
        .into_iter()
        .map(|issue| (issue.path, issue.reason))
        .collect();
    for project_root in roots {
        match inspect_project(&project_root, &options.exclusions) {
            Ok(project) => projects.push(project),
            Err(error) => report_issues.push((project_root, error.to_string())),
        }
    }
    let (worktrees, mut standalone): (Vec<DetectedProject>, Vec<DetectedProject>) = projects
        .into_iter()
        .partition(|project| project.worktree_of.is_some());
    for worktree in worktrees {
        let owner = worktree
            .worktree_of
            .as_ref()
            .and_then(|main| standalone.iter_mut().find(|project| &project.root == main));
        match owner {
            Some(owner) => owner.components.push(DetectedComponent {
                relative_path: worktree.root.to_string_lossy().to_string(),
                path: worktree.root.clone(),
                name: worktree.name.clone(),
                kind: ComponentKind::Worktree,
                stack: worktree.stack.clone(),
                remote: worktree.remote.clone(),
            }),
            None => standalone.push(worktree),
        }
    }
    standalone.sort_by(|a, b| a.root.cmp(&b.root));
    Ok(ScanReport {
        root,
        projects: standalone,
        issues: report_issues,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn write(root: &Path, relative: &str, contents: &str) {
        let path = root.join(relative);
        std::fs::create_dir_all(path.parent().expect("parent")).expect("mkdir");
        std::fs::write(path, contents).expect("write");
    }

    #[test]
    fn scans_workspace_grouping_nested_components() {
        let dir = tempfile::tempdir().expect("tempdir");
        let root = dir.path();
        write(
            root,
            "shop/package.json",
            r#"{"dependencies":{"react":"19"}}"#,
        );
        write(
            root,
            "shop/README.md",
            "# Shop\n\nAn online shop for plants.",
        );
        write(
            root,
            "shop/server/Cargo.toml",
            "[package]\nname = \"server\"\n[dependencies]\naxum = \"0.8\"",
        );
        write(root, "shop/server/src/main.rs", "fn main() {}");
        write(root, "tools/cli/Cargo.toml", "[package]\nname = \"cli\"");
        write(root, "notes/todo.md", "loose notes");
        std::fs::create_dir_all(root.join("shop/.git")).expect("git");
        let report = scan_workspace(root, &WalkOptions::default()).expect("scan");
        let names: Vec<&str> = report.projects.iter().map(|p| p.name.as_str()).collect();
        assert_eq!(names, vec!["shop", "cli"]);
        let shop = &report.projects[0];
        assert_eq!(
            shop.description.as_deref(),
            Some("An online shop for plants.")
        );
        assert!(shop.stack.contains(&"rust".to_string()));
        assert!(shop.profiles.contains(&ProjectProfile::Backend));
        assert!(shop.components.iter().any(|c| c.relative_path == "server"));
    }

    #[test]
    fn attaches_worktrees_to_their_main_repository() {
        let dir = tempfile::tempdir().expect("tempdir");
        let root = dir.path();
        write(root, "app/Cargo.toml", "[package]\nname = \"app\"");
        let worktree_git = root.join("app/.git/worktrees/feature");
        std::fs::create_dir_all(&worktree_git).expect("mkdir");
        std::fs::write(worktree_git.join("commondir"), "../..").expect("write");
        write(root, "app-feature/Cargo.toml", "[package]\nname = \"app\"");
        std::fs::write(
            root.join("app-feature/.git"),
            format!("gitdir: {}", worktree_git.display()),
        )
        .expect("write");
        let report = scan_workspace(root, &WalkOptions::default()).expect("scan");
        assert_eq!(report.projects.len(), 1);
        assert!(
            report.projects[0]
                .components
                .iter()
                .any(|component| component.kind == ComponentKind::Worktree)
        );
    }
}
