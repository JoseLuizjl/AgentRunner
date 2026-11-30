use std::path::{Path, PathBuf};

use agent_runner_config::normalize_path;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum GitLayout {
    None,
    Repository {
        git_dir: PathBuf,
    },
    Worktree {
        git_dir: PathBuf,
        main_root: Option<PathBuf>,
    },
    Submodule {
        git_dir: PathBuf,
    },
}

impl GitLayout {
    pub fn config_dir(&self) -> Option<PathBuf> {
        match self {
            GitLayout::None => None,
            GitLayout::Repository { git_dir } | GitLayout::Submodule { git_dir } => {
                Some(git_dir.clone())
            }
            GitLayout::Worktree { git_dir, main_root } => main_root
                .as_ref()
                .map(|root| root.join(".git"))
                .or_else(|| Some(git_dir.clone())),
        }
    }
}

pub fn layout(directory: &Path) -> GitLayout {
    let dot_git = directory.join(".git");
    if dot_git.is_dir() {
        return GitLayout::Repository { git_dir: dot_git };
    }
    let Ok(text) = std::fs::read_to_string(&dot_git) else {
        return GitLayout::None;
    };
    let Some(pointer) = text
        .lines()
        .find_map(|line| line.trim().strip_prefix("gitdir:"))
    else {
        return GitLayout::None;
    };
    let pointer = Path::new(pointer.trim());
    let git_dir = if pointer.is_absolute() {
        pointer.to_path_buf()
    } else {
        directory.join(pointer)
    };
    let git_dir = normalize_path(&git_dir).unwrap_or(git_dir);
    let is_worktree = git_dir
        .parent()
        .and_then(|parent| parent.file_name())
        .is_some_and(|name| name == "worktrees");
    if is_worktree {
        let common = std::fs::read_to_string(git_dir.join("commondir"))
            .ok()
            .map(|relative| git_dir.join(relative.trim()))
            .and_then(|path| normalize_path(&path).ok());
        let main_root = common
            .filter(|common| common.file_name().is_some_and(|name| name == ".git"))
            .and_then(|common| common.parent().map(Path::to_path_buf));
        GitLayout::Worktree { git_dir, main_root }
    } else {
        GitLayout::Submodule { git_dir }
    }
}

pub fn origin_url(git_dir: &Path) -> Option<String> {
    let text = std::fs::read_to_string(git_dir.join("config")).ok()?;
    let mut in_origin = false;
    for line in text.lines() {
        let trimmed = line.trim();
        if trimmed.starts_with('[') {
            in_origin = trimmed == "[remote \"origin\"]";
            continue;
        }
        if in_origin
            && let Some(value) = trimmed.strip_prefix("url")
            && let Some(value) = value.trim_start().strip_prefix('=')
        {
            return Some(sanitize_remote(value.trim()));
        }
    }
    None
}

pub fn sanitize_remote(url: &str) -> String {
    if let Some((scheme, rest)) = url.split_once("://")
        && let Some((_, host)) = rest.split_once('@')
    {
        return format!("{scheme}://{host}");
    }
    url.to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_origin_and_strips_credentials() {
        let dir = tempfile::tempdir().expect("tempdir");
        let git = dir.path().join(".git");
        std::fs::create_dir(&git).expect("mkdir");
        std::fs::write(
            git.join("config"),
            "[core]\n\tbare = false\n[remote \"origin\"]\n\turl = https://user:token@github.com/acme/app.git\n",
        )
        .expect("write");
        assert!(matches!(layout(dir.path()), GitLayout::Repository { .. }));
        assert_eq!(
            origin_url(&git).as_deref(),
            Some("https://github.com/acme/app.git")
        );
    }

    #[test]
    fn recognizes_worktrees_and_their_main_repository() {
        let dir = tempfile::tempdir().expect("tempdir");
        let main = dir.path().join("main");
        let worktree_git = main.join(".git").join("worktrees").join("feature");
        std::fs::create_dir_all(&worktree_git).expect("mkdir");
        std::fs::write(worktree_git.join("commondir"), "../..\n").expect("write");
        let worktree = dir.path().join("feature");
        std::fs::create_dir_all(&worktree).expect("mkdir");
        std::fs::write(
            worktree.join(".git"),
            format!("gitdir: {}\n", worktree_git.display()),
        )
        .expect("write");
        match layout(&worktree) {
            GitLayout::Worktree { main_root, .. } => {
                let expected = normalize_path(&main).expect("normalize");
                assert_eq!(main_root, Some(expected));
            }
            other => panic!("unexpected layout {other:?}"),
        }
    }
}
