use std::path::{Path, PathBuf};
use std::time::Duration;

use agent_runner_process::{ProcessSpec, find_executable, run};
use serde::Serialize;
use thiserror::Error;

#[derive(Debug, Error)]
pub enum GitError {
    #[error("git is not installed or not on PATH")]
    NotInstalled,
    #[error("{0} is not inside a git repository")]
    NotRepository(String),
    #[error("git {command} failed: {message}")]
    Command { command: String, message: String },
    #[error(transparent)]
    Process(#[from] agent_runner_process::ProcessError),
}

pub type GitResult<T> = Result<T, GitError>;

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct FileChange {
    pub path: String,
    pub index: char,
    pub worktree: char,
}

impl FileChange {
    pub fn is_untracked(&self) -> bool {
        self.index == '?'
    }

    pub fn is_conflicted(&self) -> bool {
        matches!(
            (self.index, self.worktree),
            ('U', _) | (_, 'U') | ('A', 'A') | ('D', 'D')
        )
    }
}

#[derive(Debug, Clone, Serialize, Default)]
pub struct Status {
    pub branch: Option<String>,
    pub head: Option<String>,
    pub upstream: Option<String>,
    pub ahead: u32,
    pub behind: u32,
    pub changes: Vec<FileChange>,
}

impl Status {
    pub fn is_dirty(&self) -> bool {
        !self.changes.is_empty()
    }

    pub fn conflicted(&self) -> Vec<&FileChange> {
        self.changes
            .iter()
            .filter(|change| change.is_conflicted())
            .collect()
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct Commit {
    pub sha: String,
    pub short_sha: String,
    pub author: String,
    pub timestamp: i64,
    pub subject: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct Branch {
    pub name: String,
    pub current: bool,
    pub upstream: Option<String>,
    pub sha: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct Worktree {
    pub path: String,
    pub head: Option<String>,
    pub branch: Option<String>,
}

#[derive(Debug, Clone)]
pub struct Git {
    program: PathBuf,
    directory: PathBuf,
}

impl Git {
    pub fn open(directory: &Path) -> GitResult<Git> {
        let program = find_executable("git").ok_or(GitError::NotInstalled)?;
        let git = Git {
            program,
            directory: directory.to_path_buf(),
        };
        let inside = git.raw(&["rev-parse", "--is-inside-work-tree"])?;
        if inside.trim() != "true" {
            return Err(GitError::NotRepository(directory.display().to_string()));
        }
        Ok(git)
    }

    pub fn try_open(directory: &Path) -> Option<Git> {
        Git::open(directory).ok()
    }

    fn raw(&self, args: &[&str]) -> GitResult<String> {
        self.raw_with_env(args, &[])
    }

    fn raw_with_env(&self, args: &[&str], env: &[(&str, &Path)]) -> GitResult<String> {
        let mut spec = ProcessSpec::new(&self.program)
            .args(["-c", "core.quotepath=off", "--no-pager"])
            .args(args.iter().copied())
            .cwd(&self.directory)
            .env("GIT_TERMINAL_PROMPT", "0")
            .env("GIT_OPTIONAL_LOCKS", "0")
            .timeout(Duration::from_secs(120));
        for (name, value) in env {
            spec = spec.env(*name, value.to_string_lossy().as_ref());
        }
        let output = run(&spec)?;
        if output.success() {
            Ok(output.stdout)
        } else {
            let message = output.combined().trim().to_string();
            if message.contains("not a git repository") {
                return Err(GitError::NotRepository(
                    self.directory.display().to_string(),
                ));
            }
            Err(GitError::Command {
                command: args.first().copied().unwrap_or_default().to_string(),
                message,
            })
        }
    }

    pub fn working_tree_id(&self) -> GitResult<String> {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let index =
            std::env::temp_dir().join(format!("agent-runner-index-{}-{nanos}", std::process::id()));
        let env = [("GIT_INDEX_FILE", index.as_path())];
        let result = (|| {
            if self.head().is_some() {
                self.raw_with_env(&["read-tree", "HEAD"], &env)?;
            }
            self.raw_with_env(&["add", "-A", "--", "."], &env)?;
            Ok(self.raw_with_env(&["write-tree"], &env)?.trim().to_string())
        })();
        let _ = std::fs::remove_file(&index);
        result
    }

    pub fn diff_from(&self, base: Option<&str>) -> GitResult<String> {
        let base = base.unwrap_or("4b825dc642cb6eb9a060e54bf8d69288fbee4904");
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let index =
            std::env::temp_dir().join(format!("agent-runner-diff-{}-{nanos}", std::process::id()));
        let env = [("GIT_INDEX_FILE", index.as_path())];
        let result = (|| {
            self.raw_with_env(&["read-tree", base], &env)?;
            self.raw_with_env(&["add", "-A", "--", "."], &env)?;
            let stat = self.raw_with_env(&["diff", "--cached", "--stat", base], &env)?;
            let patch = self.raw_with_env(&["diff", "--cached", base], &env)?;
            Ok(format!("{stat}\n{patch}"))
        })();
        let _ = std::fs::remove_file(&index);
        result
    }

    pub fn toplevel(&self) -> GitResult<String> {
        Ok(self
            .raw(&["rev-parse", "--show-toplevel"])?
            .trim()
            .to_string())
    }

    pub fn head(&self) -> Option<String> {
        self.raw(&["rev-parse", "HEAD"])
            .ok()
            .map(|sha| sha.trim().to_string())
    }

    pub fn status(&self) -> GitResult<Status> {
        let text = self.raw(&[
            "status",
            "--porcelain=v2",
            "--branch",
            "--untracked-files=all",
        ])?;
        Ok(parse_status(&text))
    }

    pub fn log(&self, limit: usize, range: Option<&str>) -> GitResult<Vec<Commit>> {
        let limit = format!("-n{limit}");
        let mut args = vec!["log", &limit, "--format=%H%x1f%h%x1f%an%x1f%at%x1f%s%x1e"];
        if let Some(range) = range {
            args.push(range);
        }
        match self.raw(&args) {
            Ok(text) => Ok(parse_log(&text)),
            Err(GitError::Command { message, .. })
                if message.contains("does not have any commits") =>
            {
                Ok(Vec::new())
            }
            Err(error) => Err(error),
        }
    }

    pub fn branches(&self) -> GitResult<Vec<Branch>> {
        let text = self.raw(&[
            "for-each-ref",
            "--format=%(HEAD)%1f%(refname:short)%1f%(upstream:short)%1f%(objectname)",
            "refs/heads",
        ])?;
        Ok(text
            .lines()
            .filter_map(|line| {
                let parts: Vec<&str> = line.split('\x1f').collect();
                (parts.len() == 4).then(|| Branch {
                    current: parts[0] == "*",
                    name: parts[1].to_string(),
                    upstream: (!parts[2].is_empty()).then(|| parts[2].to_string()),
                    sha: parts[3].to_string(),
                })
            })
            .collect())
    }

    pub fn create_tag(&self, name: &str, message: &str) -> GitResult<()> {
        self.raw(&["tag", "-a", name, "-m", message]).map(|_| ())
    }

    pub fn tags(&self, limit: usize) -> GitResult<Vec<String>> {
        let text = self.raw(&["tag", "--sort=-creatordate"])?;
        Ok(text.lines().take(limit).map(str::to_string).collect())
    }

    pub fn worktrees(&self) -> GitResult<Vec<Worktree>> {
        let text = self.raw(&["worktree", "list", "--porcelain"])?;
        let mut worktrees = Vec::new();
        let mut current: Option<Worktree> = None;
        for line in text.lines() {
            if let Some(path) = line.strip_prefix("worktree ") {
                if let Some(done) = current.take() {
                    worktrees.push(done);
                }
                current = Some(Worktree {
                    path: path.to_string(),
                    head: None,
                    branch: None,
                });
            } else if let Some(head) = line.strip_prefix("HEAD ") {
                if let Some(worktree) = current.as_mut() {
                    worktree.head = Some(head.to_string());
                }
            } else if let Some(branch) = line.strip_prefix("branch ")
                && let Some(worktree) = current.as_mut()
            {
                worktree.branch = Some(branch.trim_start_matches("refs/heads/").to_string());
            }
        }
        worktrees.extend(current);
        Ok(worktrees)
    }

    pub fn changed_files_since(&self, base: Option<&str>) -> GitResult<Vec<String>> {
        let mut files: Vec<String> = Vec::new();
        if let Some(base) = base {
            let committed = self.raw(&["diff", "--name-only", base, "HEAD"])?;
            files.extend(committed.lines().map(str::to_string));
        }
        for change in self.status()?.changes {
            files.push(change.path);
        }
        files.sort();
        files.dedup();
        files.retain(|file| !file.is_empty());
        Ok(files)
    }

    pub fn diff_stat(&self, base: Option<&str>) -> GitResult<String> {
        match base {
            Some(base) => self.raw(&["diff", "--stat", base]),
            None => self.raw(&["diff", "--stat", "HEAD"]),
        }
    }

    pub fn diff(&self, base: Option<&str>, max_bytes: usize) -> GitResult<String> {
        let text = match base {
            Some(base) => self.raw(&["diff", base])?,
            None => self.raw(&["diff", "HEAD"])?,
        };
        if text.len() > max_bytes {
            let mut cut = max_bytes;
            while !text.is_char_boundary(cut) {
                cut -= 1;
            }
            Ok(format!("{}\n[diff truncated]", &text[..cut]))
        } else {
            Ok(text)
        }
    }

    /// Changes between two tree or commit ids, such as the working trees recorded at the start and
    /// end of a session. Fails when either object is no longer in the repository.
    pub fn diff_trees(&self, from: &str, to: &str, max_bytes: usize) -> GitResult<TreeDiff> {
        for id in [from, to] {
            self.raw(&["cat-file", "-e", id])?;
        }
        let numstat = self.raw(&["diff", "--numstat", "--no-renames", from, to])?;
        let files = numstat
            .lines()
            .filter_map(|line| {
                let mut parts = line.splitn(3, '\t');
                let additions = parts.next()?.parse().ok();
                let deletions = parts.next()?.parse().ok();
                let path = parts.next()?.to_string();
                Some(DiffFile {
                    path,
                    additions,
                    deletions,
                })
            })
            .collect();
        let text = self.raw(&[
            "diff",
            "--no-color",
            "--no-ext-diff",
            "--no-renames",
            from,
            to,
        ])?;
        let truncated = text.len() > max_bytes;
        let patch = if truncated {
            let mut cut = max_bytes;
            while !text.is_char_boundary(cut) {
                cut -= 1;
            }
            text[..cut].to_string()
        } else {
            text
        };
        Ok(TreeDiff {
            files,
            patch,
            truncated,
        })
    }

    pub fn remote_url(&self, name: &str) -> Option<String> {
        self.raw(&["remote", "get-url", name])
            .ok()
            .map(|url| url.trim().to_string())
    }

    pub fn commit_paths(&self, message: &str, paths: &[String]) -> GitResult<Option<String>> {
        if paths.is_empty() {
            return Ok(None);
        }
        let mut add = vec!["add", "-A", "--"];
        add.extend(paths.iter().map(String::as_str));
        self.raw(&add)?;
        let mut staged = vec!["diff", "--cached", "--name-only", "--"];
        staged.extend(paths.iter().map(String::as_str));
        if self.raw(&staged)?.trim().is_empty() {
            return Ok(None);
        }
        let mut commit = vec!["commit", "-q", "-m", message, "--only", "--"];
        commit.extend(paths.iter().map(String::as_str));
        self.raw(&commit)?;
        Ok(self.head())
    }

    pub fn branch_exists(&self, name: &str) -> bool {
        self.raw(&[
            "rev-parse",
            "--verify",
            "--quiet",
            &format!("refs/heads/{name}"),
        ])
        .is_ok()
    }

    pub fn create_branch(&self, name: &str, start: &str) -> GitResult<()> {
        self.raw(&["branch", name, start]).map(|_| ())
    }

    pub fn delete_branch(&self, name: &str) -> GitResult<()> {
        self.raw(&["branch", "-D", name]).map(|_| ())
    }

    pub fn add_worktree(&self, path: &Path, branch: Option<&str>, start: &str) -> GitResult<()> {
        let path = path.to_string_lossy().to_string();
        match branch {
            Some(branch) => self.raw(&["worktree", "add", &path, branch]),
            None => self.raw(&["worktree", "add", "--detach", &path, start]),
        }
        .map(|_| ())
    }

    pub fn switch_to(&self, branch: &str, start: &str) -> GitResult<()> {
        if self.branch_exists(branch) {
            self.raw(&["checkout", "-q", "-f", branch])?;
        } else {
            self.raw(&["checkout", "-q", "-f", "-B", branch, start])?;
        }
        self.raw(&["clean", "-q", "-fd"]).map(|_| ())
    }

    pub fn detach_at(&self, start: &str) -> GitResult<()> {
        self.raw(&["checkout", "-q", "-f", "--detach", start])?;
        self.raw(&["clean", "-q", "-fd"]).map(|_| ())
    }

    pub fn commit_all(&self, message: &str) -> GitResult<Option<String>> {
        self.raw(&["add", "-A"])?;
        if self
            .raw(&["diff", "--cached", "--name-only"])?
            .trim()
            .is_empty()
        {
            return Ok(None);
        }
        self.raw(&["commit", "-q", "--no-verify", "-m", message])?;
        Ok(self.head())
    }

    pub fn resolve(&self, revision: &str) -> Option<String> {
        self.raw(&[
            "rev-parse",
            "--verify",
            "--quiet",
            &format!("{revision}^{{commit}}"),
        ])
        .ok()
        .map(|sha| sha.trim().to_string())
        .filter(|sha| !sha.is_empty())
    }

    pub fn is_ancestor(&self, ancestor: &str, descendant: &str) -> bool {
        self.raw(&["merge-base", "--is-ancestor", ancestor, descendant])
            .is_ok()
    }

    /// Refs outside `refs/heads` don't appear in `git branch` and aren't pushed by default,
    /// which is what makes them suitable for preserving work without touching branch lists.
    pub fn update_ref(&self, name: &str, sha: &str) -> GitResult<()> {
        self.raw(&["update-ref", name, sha]).map(|_| ())
    }

    pub fn delete_ref(&self, name: &str) -> GitResult<()> {
        self.raw(&["update-ref", "-d", name]).map(|_| ())
    }

    pub fn refs_under(&self, prefix: &str) -> GitResult<Vec<(String, String)>> {
        let text = self.raw(&[
            "for-each-ref",
            "--format=%(refname)%1f%(objectname)",
            prefix,
        ])?;
        Ok(text
            .lines()
            .filter_map(|line| {
                line.split_once('\x1f')
                    .map(|(name, sha)| (name.to_string(), sha.to_string()))
            })
            .collect())
    }

    /// Local and remote-tracking branch names, used to infer naming conventions.
    pub fn all_branch_names(&self) -> GitResult<Vec<String>> {
        let text = self.raw(&[
            "for-each-ref",
            "--format=%(refname)",
            "refs/heads",
            "refs/remotes",
        ])?;
        Ok(text
            .lines()
            .filter_map(|name| {
                name.strip_prefix("refs/heads/")
                    .map(str::to_string)
                    .or_else(|| {
                        name.strip_prefix("refs/remotes/")
                            .and_then(|rest| rest.split_once('/'))
                            .map(|(_, branch)| branch.to_string())
                            .filter(|branch| branch != "HEAD")
                    })
            })
            .collect())
    }

    pub fn current_branch(&self) -> Option<String> {
        self.raw(&["symbolic-ref", "--quiet", "--short", "HEAD"])
            .ok()
            .map(|name| name.trim().to_string())
            .filter(|name| !name.is_empty())
    }

    /// Squashes `revision` onto the current branch as one commit. Conflicts leave the
    /// worktree as it was.
    pub fn squash_merge(&self, revision: &str, message: &str) -> GitResult<MergeOutcome> {
        if let Err(error) = self.raw(&["merge", "--squash", "--no-commit", revision]) {
            let conflicts: Vec<String> = self
                .raw(&["diff", "--name-only", "--diff-filter=U"])
                .map(|text| text.lines().map(str::to_string).collect())
                .unwrap_or_default();
            let _ = self.raw(&["reset", "--hard", "-q"]);
            return if conflicts.is_empty() {
                Err(error)
            } else {
                Ok(MergeOutcome::Conflict(conflicts))
            };
        }
        if self
            .raw(&["diff", "--cached", "--name-only"])?
            .trim()
            .is_empty()
        {
            return Ok(MergeOutcome::Merged(self.head().unwrap_or_default()));
        }
        self.raw(&["commit", "-q", "--no-verify", "-m", message])?;
        Ok(MergeOutcome::Merged(self.head().unwrap_or_default()))
    }

    pub fn merge_no_ff(&self, branch: &str, message: &str) -> GitResult<MergeOutcome> {
        match self.raw(&["merge", "--no-ff", "--no-edit", "-m", message, branch]) {
            Ok(_) => Ok(MergeOutcome::Merged(self.head().unwrap_or_default())),
            Err(error) => {
                let conflicts: Vec<String> = self
                    .raw(&["diff", "--name-only", "--diff-filter=U"])
                    .map(|text| text.lines().map(str::to_string).collect())
                    .unwrap_or_default();
                let _ = self.raw(&["merge", "--abort"]);
                if conflicts.is_empty() {
                    Err(error)
                } else {
                    Ok(MergeOutcome::Conflict(conflicts))
                }
            }
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MergeOutcome {
    Merged(String),
    Conflict(Vec<String>),
}

pub fn parse_status(text: &str) -> Status {
    let mut status = Status::default();
    for line in text.lines() {
        if let Some(rest) = line.strip_prefix("# branch.oid ") {
            status.head = (rest != "(initial)").then(|| rest.to_string());
        } else if let Some(rest) = line.strip_prefix("# branch.head ") {
            status.branch = (rest != "(detached)").then(|| rest.to_string());
        } else if let Some(rest) = line.strip_prefix("# branch.upstream ") {
            status.upstream = Some(rest.to_string());
        } else if let Some(rest) = line.strip_prefix("# branch.ab ") {
            for part in rest.split_whitespace() {
                if let Some(ahead) = part.strip_prefix('+') {
                    status.ahead = ahead.parse().unwrap_or(0);
                } else if let Some(behind) = part.strip_prefix('-') {
                    status.behind = behind.parse().unwrap_or(0);
                }
            }
        } else if let Some(rest) = line.strip_prefix("? ") {
            status.changes.push(FileChange {
                path: rest.to_string(),
                index: '?',
                worktree: '?',
            });
        } else if line.starts_with("1 ") || line.starts_with("2 ") || line.starts_with("u ") {
            let fields: Vec<&str> = line
                .splitn(
                    if line.starts_with("1 ") {
                        9
                    } else if line.starts_with("2 ") {
                        10
                    } else {
                        11
                    },
                    ' ',
                )
                .collect();
            let xy: Vec<char> = fields
                .get(1)
                .map(|xy| xy.chars().collect())
                .unwrap_or_default();
            let path = fields
                .last()
                .map(|path| path.split('\t').next().unwrap_or(path))
                .unwrap_or_default();
            status.changes.push(FileChange {
                path: path.to_string(),
                index: xy.first().copied().unwrap_or('.'),
                worktree: xy.get(1).copied().unwrap_or('.'),
            });
        }
    }
    status
}

fn parse_log(text: &str) -> Vec<Commit> {
    text.split('\x1e')
        .filter_map(|record| {
            let parts: Vec<&str> = record.trim().split('\x1f').collect();
            (parts.len() == 5).then(|| Commit {
                sha: parts[0].to_string(),
                short_sha: parts[1].to_string(),
                author: parts[2].to_string(),
                timestamp: parts[3].parse().unwrap_or(0),
                subject: parts[4].to_string(),
            })
        })
        .collect()
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct DiffFile {
    pub path: String,
    /// `None` for binary files.
    pub additions: Option<u64>,
    pub deletions: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct TreeDiff {
    pub files: Vec<DiffFile>,
    pub patch: String,
    pub truncated: bool,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_porcelain_v2_status() {
        let text = "# branch.oid abc123\n# branch.head main\n# branch.upstream origin/main\n# branch.ab +2 -1\n1 .M N... 100644 100644 100644 aaa bbb src/lib.rs\n2 R. N... 100644 100644 100644 aaa bbb R100 new.rs\told.rs\nu UU N... 100644 100644 100644 100644 aaa bbb ccc conflict.rs\n? notes.md\n";
        let status = parse_status(text);
        assert_eq!(status.branch.as_deref(), Some("main"));
        assert_eq!((status.ahead, status.behind), (2, 1));
        let paths: Vec<&str> = status.changes.iter().map(|c| c.path.as_str()).collect();
        assert_eq!(
            paths,
            vec!["src/lib.rs", "new.rs", "conflict.rs", "notes.md"]
        );
        assert_eq!(status.conflicted().len(), 1);
        assert!(status.changes[3].is_untracked());
    }

    #[test]
    fn works_against_a_real_repository() {
        if find_executable("git").is_none() {
            return;
        }
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path();
        let git_cmd = |args: &[&str]| {
            run(&ProcessSpec::new("git").args(args.iter().copied()).cwd(path)).expect("git");
        };
        git_cmd(&["init", "-q", "-b", "main"]);
        git_cmd(&["config", "user.email", "test@example.com"]);
        git_cmd(&["config", "user.name", "Test"]);
        git_cmd(&["config", "commit.gpgsign", "false"]);
        std::fs::write(path.join("a.txt"), "one").expect("write");
        let git = Git::open(path).expect("open");
        assert!(git.head().is_none());
        assert_eq!(git.log(5, None).expect("log").len(), 0);
        let head = git
            .commit_paths("first", &["a.txt".into()])
            .expect("commit");
        assert!(head.is_some());
        std::fs::write(path.join("a.txt"), "two").expect("write");
        std::fs::write(path.join("b.txt"), "new").expect("write");
        let before = git.working_tree_id().expect("tree");
        assert_eq!(before, git.working_tree_id().expect("same tree"));
        let changed = git.changed_files_since(head.as_deref()).expect("changes");
        assert_eq!(changed, vec!["a.txt".to_string(), "b.txt".to_string()]);
        assert_eq!(git.log(5, None).expect("log")[0].subject, "first");
        assert_eq!(git.branches().expect("branches")[0].name, "main");
        std::fs::write(path.join("staged.txt"), "unrelated").expect("write");
        let after = git.working_tree_id().expect("changed tree");
        assert_ne!(before, after);
        let diff = git.diff_trees(&before, &after, 10_000).expect("diff");
        assert_eq!(
            diff.files,
            vec![DiffFile {
                path: "staged.txt".into(),
                additions: Some(1),
                deletions: Some(0),
            }]
        );
        assert!(diff.patch.contains("+unrelated") && !diff.truncated);
        assert!(git.diff_trees(&before, &after, 10).expect("diff").truncated);
        assert!(
            git.diff_trees(&before, "0123456789abcdef0123456789abcdef01234567", 100)
                .is_err()
        );
        assert_eq!(
            git.raw(&["diff", "--cached", "--name-only"])
                .expect("index")
                .trim(),
            "",
            "the snapshot must not touch the real index"
        );
        git_cmd(&["add", "staged.txt"]);
        let task_commit = git
            .commit_paths("task", &["b.txt".into()])
            .expect("commit")
            .expect("sha");
        let committed = git
            .raw(&["show", "--name-only", "--format=", &task_commit])
            .expect("show");
        assert_eq!(committed.trim(), "b.txt");
        let still_staged = git
            .raw(&["diff", "--cached", "--name-only"])
            .expect("staged");
        assert_eq!(still_staged.trim(), "staged.txt");
    }

    #[test]
    fn reports_non_repositories() {
        if find_executable("git").is_none() {
            return;
        }
        let dir = tempfile::tempdir().expect("tempdir");
        assert!(Git::open(dir.path()).is_err());
    }

    #[test]
    fn worktrees_branches_and_merges() {
        if find_executable("git").is_none() {
            return;
        }
        let dir = tempfile::tempdir().expect("tempdir");
        let repo = dir.path().join("repo");
        std::fs::create_dir(&repo).expect("mkdir");
        let git_cmd = |cwd: &Path, args: &[&str]| {
            run(&ProcessSpec::new("git").args(args.iter().copied()).cwd(cwd)).expect("git");
        };
        git_cmd(&repo, &["init", "-q", "-b", "main"]);
        git_cmd(&repo, &["config", "user.email", "test@example.com"]);
        git_cmd(&repo, &["config", "user.name", "Test"]);
        git_cmd(&repo, &["config", "commit.gpgsign", "false"]);
        std::fs::write(repo.join("shared.txt"), "base\n").expect("write");
        let main = Git::open(&repo).expect("open");
        main.commit_all("base").expect("commit").expect("sha");
        main.create_branch("integration", "HEAD").expect("branch");
        assert!(main.branch_exists("integration"));

        let integration_path = dir.path().join("integration");
        main.add_worktree(&integration_path, Some("integration"), "integration")
            .expect("integration worktree");
        let slot_path = dir.path().join("slot");
        main.add_worktree(&slot_path, None, "integration")
            .expect("slot");
        let slot = Git::open(&slot_path).expect("slot git");
        let integration = Git::open(&integration_path).expect("integration git");

        slot.switch_to("task-a", "integration").expect("task a");
        std::fs::write(slot_path.join("a.txt"), "a").expect("write");
        slot.commit_all("task a").expect("commit").expect("sha");
        slot.detach_at("integration").expect("detach");
        assert!(matches!(
            integration.merge_no_ff("task-a", "merge a").expect("merge"),
            MergeOutcome::Merged(_)
        ));
        assert!(integration_path.join("a.txt").exists());
        main.delete_branch("task-a").expect("delete");

        slot.switch_to("task-b", "integration").expect("task b");
        std::fs::write(slot_path.join("shared.txt"), "from b\n").expect("write");
        slot.commit_all("task b").expect("commit");
        std::fs::write(integration_path.join("shared.txt"), "from integration\n").expect("write");
        integration.commit_all("concurrent change").expect("commit");
        slot.detach_at("integration").expect("detach");
        match integration.merge_no_ff("task-b", "merge b").expect("merge") {
            MergeOutcome::Conflict(files) => assert_eq!(files, vec!["shared.txt".to_string()]),
            other => panic!("expected a conflict, got {other:?}"),
        }
        assert!(
            integration.status().expect("status").changes.is_empty(),
            "merge was aborted"
        );
        assert_eq!(
            std::fs::read_to_string(repo.join("shared.txt")).expect("read"),
            "base\n",
            "the main checkout is never touched"
        );
    }
}
