//! Which repository instruction files each provider reads on its own, following the provider's
//! documented rules. Agent Runner starts sessions at the project root (or the same place in a
//! worktree), so "at start" means files the provider reads before the first turn.

use std::collections::HashSet;
use std::path::PathBuf;

use serde::Serialize;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Loading {
    /// Read before the session's first turn.
    AtStart,
    /// Read once the agent works on files in that directory.
    InDirectory,
    NotLoaded,
    /// The provider's documentation doesn't say.
    Undocumented,
}

impl Loading {
    /// Files the agent won't see unless something points it to them.
    pub fn needs_pointer(self) -> bool {
        matches!(self, Loading::NotLoaded | Loading::Undocumented)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InstructionFile {
    /// Relative to the project root, with `/` separators.
    pub path: String,
    pub size_bytes: u64,
    /// Project-relative files this one pulls in with `@path` imports (Claude Code).
    pub imports: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct NativeLoading {
    pub path: String,
    pub loading: Loading,
    pub reason: String,
}

/// User settings that change what a provider loads. Defaults are each provider's defaults.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct InstructionSettings {
    /// Claude Code's "Project instructions" setting (`instructionFiles`).
    pub claude_instruction_files: Option<String>,
    pub codex_fallback_filenames: Vec<String>,
    pub codex_max_bytes: Option<u64>,
}

const CODEX_DEFAULT_MAX_BYTES: u64 = 32 * 1024;
const CLAUDE_INSTRUCTIONS_POINTER: &str =
    "/pluginConfigs/cc-plugin-agents-md@builtin/options/instructionFiles";

impl InstructionSettings {
    /// Reads the settings from the user's Claude Code and Codex configuration.
    pub fn from_environment() -> InstructionSettings {
        let mut settings = InstructionSettings::default();
        if let Some(home) = directories::BaseDirs::new().map(|dirs| dirs.home_dir().to_path_buf())
            && let Ok(text) = std::fs::read_to_string(home.join(".claude").join("settings.json"))
            && let Ok(value) = serde_json::from_str::<serde_json::Value>(&text)
        {
            settings.claude_instruction_files = value
                .pointer(CLAUDE_INSTRUCTIONS_POINTER)
                .and_then(serde_json::Value::as_str)
                .map(str::to_string);
        }
        if let Some(text) = crate::codex::codex_config_text()
            && let Ok(config) = text.parse::<toml::Table>()
        {
            settings.codex_max_bytes = config
                .get("project_doc_max_bytes")
                .and_then(toml::Value::as_integer)
                .and_then(|value| u64::try_from(value).ok());
            settings.codex_fallback_filenames = config
                .get("project_doc_fallback_filenames")
                .and_then(toml::Value::as_array)
                .map(|names| {
                    names
                        .iter()
                        .filter_map(toml::Value::as_str)
                        .map(str::to_string)
                        .collect()
                })
                .unwrap_or_default();
        }
        settings
    }
}

/// The user-level instruction files a provider reads for every project, if they exist, with the
/// home directory shown as `~`.
pub fn global_instruction_files(provider: &str) -> Vec<String> {
    let Some(home) = directories::BaseDirs::new().map(|dirs| dirs.home_dir().to_path_buf()) else {
        return Vec::new();
    };
    let candidates: Vec<PathBuf> = match provider {
        "claude" => vec![home.join(".claude").join("CLAUDE.md")],
        "codex" => {
            let codex_home = std::env::var_os("CODEX_HOME")
                .filter(|value| !value.is_empty())
                .map(PathBuf::from)
                .unwrap_or_else(|| home.join(".codex"));
            // Codex uses the first of these that exists and isn't empty.
            ["AGENTS.override.md", "AGENTS.md"]
                .iter()
                .map(|name| codex_home.join(name))
                .filter(|path| std::fs::metadata(path).is_ok_and(|meta| meta.len() > 0))
                .take(1)
                .collect()
        }
        "antigravity" => vec![home.join(".gemini").join("GEMINI.md")],
        _ => Vec::new(),
    };
    candidates
        .into_iter()
        .filter(|path| path.is_file())
        .map(|path| match path.strip_prefix(&home) {
            Ok(relative) => format!("~/{}", relative.to_string_lossy().replace('\\', "/")),
            Err(_) => path.to_string_lossy().to_string(),
        })
        .collect()
}

pub fn native_loading(
    provider: &str,
    files: &[InstructionFile],
    settings: &InstructionSettings,
) -> Vec<NativeLoading> {
    match provider {
        "claude" => claude(files, settings),
        "codex" => codex(files, settings),
        "antigravity" => antigravity(files),
        other => files
            .iter()
            .map(|file| NativeLoading {
                path: file.path.clone(),
                loading: Loading::Undocumented,
                reason: format!("Agent Runner doesn't know how {other} loads instruction files"),
            })
            .collect(),
    }
}

/// Whether a provider finds a project skill on its own. Sessions start at the project root.
pub fn native_skill_loading(provider: &str, path: &str) -> NativeLoading {
    let (claude_scope, codex_root) = (
        path.split_once(".claude/skills/")
            .filter(|(_, rest)| rest.matches('/').count() == 1)
            .map(|(before, _)| before.trim_end_matches('/')),
        path.starts_with(".agents/skills/"),
    );
    match provider {
        "claude" => match claude_scope {
            Some("") => loaded(
                path,
                Loading::AtStart,
                "Claude Code lists the skill at start and reads it when it uses it",
            ),
            Some(dir) => loaded(
                path,
                Loading::InDirectory,
                format!("Claude Code adds the skill once it works on files in {dir}/"),
            ),
            None => loaded(
                path,
                Loading::NotLoaded,
                "Claude Code reads skills from .claude/skills/<name>/SKILL.md",
            ),
        },
        "codex" if codex_root => loaded(
            path,
            Loading::AtStart,
            "Codex lists the skill at start and reads it when it uses it",
        ),
        "codex" => loaded(
            path,
            Loading::NotLoaded,
            "Codex reads skills from .agents/skills between the working directory and the project root",
        ),
        other => loaded(
            path,
            Loading::Undocumented,
            format!("Agent Runner doesn't know how {other} loads skills"),
        ),
    }
}

fn split(path: &str) -> (&str, &str) {
    path.rsplit_once('/').unwrap_or(("", path))
}

/// The directory a file applies to: files under `.claude/` apply to the directory holding it.
fn scope(dir: &str) -> &str {
    if dir == ".claude" {
        ""
    } else {
        dir.strip_suffix("/.claude").unwrap_or(dir)
    }
}

fn loaded(path: &str, loading: Loading, reason: impl Into<String>) -> NativeLoading {
    NativeLoading {
        path: path.to_string(),
        loading,
        reason: reason.into(),
    }
}

fn claude(files: &[InstructionFile], settings: &InstructionSettings) -> Vec<NativeLoading> {
    let mode = settings
        .claude_instruction_files
        .as_deref()
        .unwrap_or("claude-md-or-agents-md");
    let is_claude_file = |name: &str| matches!(name, "CLAUDE.md" | "CLAUDE.local.md");
    let claude_dirs: HashSet<&str> = files
        .iter()
        .map(|file| split(&file.path))
        .filter(|(_, name)| is_claude_file(name))
        .map(|(dir, _)| scope(dir))
        .collect();
    let mut result: Vec<NativeLoading> = files
        .iter()
        .map(|file| {
            let (dir, name) = split(&file.path);
            let at = scope(dir);
            let is_rule = dir == ".claude/rules" || dir.ends_with("/.claude/rules");
            if is_claude_file(name) || is_rule {
                let rule_scope = if is_rule {
                    dir.trim_end_matches("/.claude/rules").trim_end_matches(".claude/rules")
                } else {
                    at
                };
                if !rule_scope.is_empty() {
                    return loaded(
                        &file.path,
                        Loading::InDirectory,
                        format!("Read when Claude Code works on files in {rule_scope}/"),
                    );
                }
                if mode == "managed-only" {
                    return loaded(&file.path, Loading::NotLoaded, "Project instructions is set to managed-only");
                }
                return loaded(&file.path, Loading::AtStart, "Read at start");
            }
            if name != "AGENTS.md" {
                return loaded(&file.path, Loading::NotLoaded, format!("Claude Code doesn't read {name}"));
            }
            match mode {
                "claude-md" | "managed-only" => {
                    loaded(&file.path, Loading::NotLoaded, format!("Project instructions is set to {mode}"))
                }
                "claude-md-and-agents-md" if at.is_empty() => {
                    loaded(&file.path, Loading::AtStart, "Read at start, after CLAUDE.md")
                }
                "claude-md-and-agents-md" => loaded(
                    &file.path,
                    Loading::InDirectory,
                    format!("Read when Claude Code works on files in {at}/"),
                ),
                _ if claude_dirs.contains("") || (!at.is_empty() && claude_dirs.contains(at)) => loaded(
                    &file.path,
                    Loading::NotLoaded,
                    "Claude Code reads CLAUDE.md instead when both exist; import it with @AGENTS.md to use both",
                ),
                _ if at.is_empty() => loaded(
                    &file.path,
                    Loading::AtStart,
                    "Read at start because there is no CLAUDE.md (Claude Code 2.1.277 or later)",
                ),
                _ => loaded(
                    &file.path,
                    Loading::InDirectory,
                    format!("Read when Claude Code works on files in {at}/, since there is no CLAUDE.md"),
                ),
            }
        })
        .collect();
    // An `@path` import loads the imported file wherever the importing file loads.
    let importers: Vec<(String, Loading, Vec<String>)> = files
        .iter()
        .zip(&result)
        .filter(|(_, state)| matches!(state.loading, Loading::AtStart | Loading::InDirectory))
        .map(|(file, state)| (file.path.clone(), state.loading, file.imports.clone()))
        .collect();
    for state in result
        .iter_mut()
        .filter(|state| state.loading.needs_pointer())
    {
        if let Some((importer, loading, _)) = importers
            .iter()
            .find(|(_, _, imports)| imports.contains(&state.path))
        {
            state.loading = *loading;
            state.reason = format!("Imported by {importer}");
        }
    }
    result
}

fn codex(files: &[InstructionFile], settings: &InstructionSettings) -> Vec<NativeLoading> {
    let mut names: Vec<&str> = vec!["AGENTS.override.md", "AGENTS.md"];
    for name in &settings.codex_fallback_filenames {
        if !name.is_empty() && !name.contains('/') && !names.contains(&name.as_str()) {
            names.push(name);
        }
    }
    let max_bytes = settings.codex_max_bytes.unwrap_or(CODEX_DEFAULT_MAX_BYTES);
    let chosen = names
        .iter()
        .copied()
        .find(|name| files.iter().any(|file| file.path == *name));
    files
        .iter()
        .map(|file| {
            let (dir, name) = split(&file.path);
            if !names.contains(&name) {
                return loaded(&file.path, Loading::NotLoaded, format!("Codex doesn't read {name}"));
            }
            if max_bytes == 0 {
                return loaded(
                    &file.path,
                    Loading::NotLoaded,
                    "project_doc_max_bytes is 0, which turns project instructions off",
                );
            }
            if !dir.is_empty() {
                return loaded(
                    &file.path,
                    Loading::NotLoaded,
                    "Codex reads instructions from the project root down to the directory it starts in, and sessions start at the root",
                );
            }
            match chosen {
                Some(first) if first == name && file.size_bytes > max_bytes => loaded(
                    &file.path,
                    Loading::AtStart,
                    format!("Read at start, but cut off at project_doc_max_bytes ({max_bytes} bytes)"),
                ),
                Some(first) if first == name => loaded(&file.path, Loading::AtStart, "Read at start"),
                Some(first) => loaded(
                    &file.path,
                    Loading::NotLoaded,
                    format!("{first} takes precedence in the same directory"),
                ),
                None => loaded(&file.path, Loading::NotLoaded, "Not read"),
            }
        })
        .collect()
}

fn antigravity(files: &[InstructionFile]) -> Vec<NativeLoading> {
    files
        .iter()
        .map(|file| {
            let (dir, name) = split(&file.path);
            match (dir.is_empty(), matches!(name, "GEMINI.md" | "AGENTS.md")) {
                (true, true) => loaded(&file.path, Loading::AtStart, "Read at start"),
                (false, true) => loaded(
                    &file.path,
                    Loading::Undocumented,
                    "Antigravity documents only the files at the workspace root",
                ),
                _ => loaded(
                    &file.path,
                    Loading::NotLoaded,
                    format!("Antigravity doesn't read {name}"),
                ),
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn skills_load_from_each_providers_own_folders() {
        let state = |provider: &str, path: &str| native_skill_loading(provider, path).loading;
        assert_eq!(
            state("claude", ".claude/skills/deploy/SKILL.md"),
            Loading::AtStart
        );
        assert_eq!(
            state("claude", "web/.claude/skills/ui/SKILL.md"),
            Loading::InDirectory
        );
        assert_eq!(
            state("claude", ".agents/skills/review/SKILL.md"),
            Loading::NotLoaded
        );
        assert_eq!(
            state("codex", ".agents/skills/design/tokens/SKILL.md"),
            Loading::AtStart
        );
        assert_eq!(
            state("codex", "web/.agents/skills/ui/SKILL.md"),
            Loading::NotLoaded
        );
        assert_eq!(
            state("codex", ".claude/skills/deploy/SKILL.md"),
            Loading::NotLoaded
        );
        assert_eq!(
            state("antigravity", ".agents/skills/review/SKILL.md"),
            Loading::Undocumented
        );
    }

    fn file(path: &str) -> InstructionFile {
        InstructionFile {
            path: path.into(),
            size_bytes: 100,
            imports: Vec::new(),
        }
    }

    fn states(
        provider: &str,
        files: &[InstructionFile],
        settings: &InstructionSettings,
    ) -> Vec<(String, Loading)> {
        native_loading(provider, files, settings)
            .into_iter()
            .map(|state| (state.path, state.loading))
            .collect()
    }

    fn pairs(expected: &[(&str, Loading)]) -> Vec<(String, Loading)> {
        expected
            .iter()
            .map(|(path, loading)| (path.to_string(), *loading))
            .collect()
    }

    #[test]
    fn claude_reads_agents_md_only_without_a_claude_md() {
        let defaults = InstructionSettings::default();
        assert_eq!(
            states(
                "claude",
                &[file("AGENTS.md"), file("api/AGENTS.md")],
                &defaults
            ),
            pairs(&[
                ("AGENTS.md", Loading::AtStart),
                ("api/AGENTS.md", Loading::InDirectory)
            ])
        );
        assert_eq!(
            states(
                "claude",
                &[
                    file("AGENTS.md"),
                    file("CLAUDE.md"),
                    file("api/CLAUDE.md"),
                    file(".claude/rules/tests.md")
                ],
                &defaults
            ),
            pairs(&[
                ("AGENTS.md", Loading::NotLoaded),
                ("CLAUDE.md", Loading::AtStart),
                ("api/CLAUDE.md", Loading::InDirectory),
                (".claude/rules/tests.md", Loading::AtStart),
            ])
        );
        let mut importer = file("CLAUDE.md");
        importer.imports = vec!["AGENTS.md".into()];
        let imported = native_loading("claude", &[file("AGENTS.md"), importer], &defaults);
        assert_eq!(imported[0].loading, Loading::AtStart);
        assert_eq!(imported[0].reason, "Imported by CLAUDE.md");
        let both = InstructionSettings {
            claude_instruction_files: Some("claude-md-and-agents-md".into()),
            ..InstructionSettings::default()
        };
        assert_eq!(
            states(
                "claude",
                &[file("AGENTS.md"), file("CLAUDE.md"), file("GEMINI.md")],
                &both
            ),
            pairs(&[
                ("AGENTS.md", Loading::AtStart),
                ("CLAUDE.md", Loading::AtStart),
                ("GEMINI.md", Loading::NotLoaded),
            ])
        );
    }

    #[test]
    fn codex_reads_the_root_file_with_override_precedence_and_a_byte_limit() {
        let defaults = InstructionSettings::default();
        assert_eq!(
            states(
                "codex",
                &[
                    file("AGENTS.md"),
                    file("AGENTS.override.md"),
                    file("web/AGENTS.md"),
                    file("CLAUDE.md")
                ],
                &defaults
            ),
            pairs(&[
                ("AGENTS.md", Loading::NotLoaded),
                ("AGENTS.override.md", Loading::AtStart),
                ("web/AGENTS.md", Loading::NotLoaded),
                ("CLAUDE.md", Loading::NotLoaded),
            ])
        );
        let mut large = file("AGENTS.md");
        large.size_bytes = 40_000;
        let cut = native_loading("codex", &[large], &defaults);
        assert!(cut[0].reason.contains("32768 bytes"), "{}", cut[0].reason);
        let fallback = InstructionSettings {
            codex_fallback_filenames: vec!["CLAUDE.md".into()],
            ..InstructionSettings::default()
        };
        assert_eq!(
            states("codex", &[file("CLAUDE.md")], &fallback),
            pairs(&[("CLAUDE.md", Loading::AtStart)])
        );
        let off = InstructionSettings {
            codex_max_bytes: Some(0),
            ..InstructionSettings::default()
        };
        assert_eq!(
            states("codex", &[file("AGENTS.md")], &off),
            pairs(&[("AGENTS.md", Loading::NotLoaded)])
        );
    }

    #[test]
    fn antigravity_and_unknown_tools_are_not_guessed() {
        let defaults = InstructionSettings::default();
        assert_eq!(
            states(
                "antigravity",
                &[file("GEMINI.md"), file("app/AGENTS.md"), file("CLAUDE.md")],
                &defaults
            ),
            pairs(&[
                ("GEMINI.md", Loading::AtStart),
                ("app/AGENTS.md", Loading::Undocumented),
                ("CLAUDE.md", Loading::NotLoaded),
            ])
        );
        assert_eq!(
            states("my-script", &[file("AGENTS.md")], &defaults),
            pairs(&[("AGENTS.md", Loading::Undocumented)])
        );
    }
}
