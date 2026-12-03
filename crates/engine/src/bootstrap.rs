use std::path::Path;

use agent_runner_config::{ProjectConfig, VerificationCommand};

fn command(name: &str, run: &str, timeout_minutes: u32, required: bool) -> VerificationCommand {
    VerificationCommand {
        name: name.to_string(),
        run: run.to_string(),
        timeout_minutes,
        required,
    }
}

fn node_runner(root: &Path) -> &'static str {
    if root.join("pnpm-lock.yaml").is_file() {
        "pnpm"
    } else if root.join("yarn.lock").is_file() {
        "yarn"
    } else if root.join("bun.lockb").is_file() || root.join("bun.lock").is_file() {
        "bun"
    } else {
        "npm"
    }
}

fn host_preset_prefixes() -> &'static [&'static str] {
    if cfg!(windows) {
        &["win", "windows", "msvc"]
    } else if cfg!(target_os = "macos") {
        &["mac", "macos", "darwin", "osx"]
    } else {
        &["linux", "unix", "gcc", "clang"]
    }
}

fn preset_names(presets: &serde_json::Value, kind: &str) -> Vec<(String, Option<String>)> {
    presets
        .get(kind)
        .and_then(|list| list.as_array())
        .map(|list| {
            list.iter()
                .filter(|preset| preset.get("hidden").and_then(|h| h.as_bool()) != Some(true))
                .filter_map(|preset| {
                    let name = preset.get("name")?.as_str()?.to_string();
                    let configure = preset
                        .get("configurePreset")
                        .and_then(|c| c.as_str())
                        .map(str::to_string);
                    Some((name, configure))
                })
                .collect()
        })
        .unwrap_or_default()
}

fn cmake_commands(root: &Path) -> Vec<VerificationCommand> {
    let presets = std::fs::read_to_string(root.join("CMakePresets.json"))
        .ok()
        .and_then(|text| serde_json::from_str::<serde_json::Value>(&text).ok());
    if let Some(presets) = presets {
        let configure = preset_names(&presets, "configurePresets");
        let builds = preset_names(&presets, "buildPresets");
        let tests = preset_names(&presets, "testPresets");
        let on_host = |name: &str| {
            let lower = name.to_ascii_lowercase();
            host_preset_prefixes()
                .iter()
                .any(|prefix| lower.starts_with(prefix))
        };
        let chosen = configure
            .iter()
            .map(|(name, _)| name.as_str())
            .filter(|name| on_host(name))
            .min_by_key(|name| {
                let lower = name.to_ascii_lowercase();
                (!lower.contains("dev"), lower.contains("asan"), name.len())
            });
        if let Some(chosen) = chosen {
            let build = builds
                .iter()
                .find(|(_, configure)| configure.as_deref() == Some(chosen))
                .map(|(name, _)| name.clone());
            let test = tests
                .iter()
                .find(|(_, configure)| configure.as_deref() == Some(chosen))
                .map(|(name, _)| name.clone());
            if let (Some(build), Some(test)) = (build, test) {
                return vec![
                    command(
                        "build",
                        &format!("cmake --preset {chosen} && cmake --build --preset {build}"),
                        60,
                        true,
                    ),
                    command(
                        "test",
                        &format!("ctest --preset {test} --output-on-failure"),
                        30,
                        true,
                    ),
                ];
            }
        }
    }
    vec![
        command(
            "build",
            "cmake -S . -B build && cmake --build build",
            60,
            true,
        ),
        command(
            "test",
            "ctest --test-dir build --output-on-failure",
            30,
            true,
        ),
    ]
}

pub fn detect_verification(root: &Path) -> Vec<VerificationCommand> {
    let mut commands = Vec::new();
    if root.join("CMakeLists.txt").is_file() {
        commands.extend(cmake_commands(root));
    }
    if root.join("Cargo.toml").is_file() {
        commands.push(command(
            "build",
            "cargo build --workspace --all-targets",
            30,
            true,
        ));
        commands.push(command("test", "cargo test --workspace", 30, true));
        commands.push(command(
            "lint",
            "cargo clippy --workspace --all-targets",
            20,
            false,
        ));
    }
    if let Ok(text) = std::fs::read_to_string(root.join("package.json"))
        && let Ok(manifest) = serde_json::from_str::<serde_json::Value>(&text)
        && let Some(scripts) = manifest
            .get("scripts")
            .and_then(|scripts| scripts.as_object())
    {
        let runner = node_runner(root);
        for (script, name, required) in [
            ("typecheck", "typecheck", true),
            ("lint", "lint", false),
            ("build", "build", true),
            ("test", "test", true),
        ] {
            let Some(body) = scripts.get(script).and_then(|value| value.as_str()) else {
                continue;
            };
            if body.contains("no test specified") {
                continue;
            }
            let run = if script == "test" && runner == "npm" {
                "npm test".to_string()
            } else {
                format!("{runner} run {script}")
            };
            commands.push(command(name, &run, 20, required));
        }
    }
    let python = root.join("pyproject.toml").is_file() || root.join("setup.py").is_file();
    if python && (root.join("tests").is_dir() || root.join("pytest.ini").is_file()) {
        commands.push(command("test", "python -m pytest", 30, true));
    }
    if root.join("go.mod").is_file() {
        commands.push(command("build", "go build ./...", 20, true));
        commands.push(command("test", "go test ./...", 30, true));
    }
    let has_dotnet = std::fs::read_dir(root)
        .map(|entries| {
            entries.flatten().any(|entry| {
                entry
                    .path()
                    .extension()
                    .is_some_and(|ext| ext == "sln" || ext == "csproj")
            })
        })
        .unwrap_or(false);
    if has_dotnet {
        commands.push(command("build", "dotnet build", 30, true));
        commands.push(command("test", "dotnet test", 30, true));
    }
    if root.join("gradlew").is_file() || root.join("gradlew.bat").is_file() {
        let wrapper = if cfg!(windows) {
            "gradlew.bat"
        } else {
            "./gradlew"
        };
        commands.push(command("build", &format!("{wrapper} build"), 40, true));
    }
    commands
}

pub fn initial_config(root: &Path, name: Option<String>) -> ProjectConfig {
    let mut config = ProjectConfig::default();
    config.project.name = name;
    config.verify = detect_verification(root);
    config
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detects_rust_and_node_commands() {
        let dir = tempfile::tempdir().expect("tempdir");
        std::fs::write(dir.path().join("Cargo.toml"), "[package]").expect("write");
        std::fs::write(
            dir.path().join("package.json"),
            r#"{"scripts":{"build":"vite build","test":"echo \"Error: no test specified\" && exit 1","lint":"eslint ."}}"#,
        )
        .expect("write");
        std::fs::write(dir.path().join("pnpm-lock.yaml"), "").expect("write");
        let commands = detect_verification(dir.path());
        let runs: Vec<&str> = commands.iter().map(|c| c.run.as_str()).collect();
        assert!(runs.contains(&"cargo test --workspace"));
        assert!(runs.contains(&"pnpm run build"));
        assert!(runs.contains(&"pnpm run lint"));
        assert!(
            !runs
                .iter()
                .any(|run| run.contains("test") && run.contains("pnpm"))
        );
    }

    #[test]
    fn detects_cmake_presets_for_the_host_platform() {
        let dir = tempfile::tempdir().expect("tempdir");
        std::fs::write(dir.path().join("CMakeLists.txt"), "project(x)").expect("write");
        std::fs::write(
            dir.path().join("CMakePresets.json"),
            r#"{"version":6,
                "configurePresets":[{"name":"base","hidden":true},
                    {"name":"win-asan"},{"name":"win-dev"},{"name":"linux-dev"},{"name":"macos-dev"},{"name":"linux-asan"}],
                "buildPresets":[{"name":"win-dev","configurePreset":"win-dev"},{"name":"linux-dev","configurePreset":"linux-dev"},{"name":"macos-dev","configurePreset":"macos-dev"}],
                "testPresets":[{"name":"win-dev","configurePreset":"win-dev"},{"name":"linux-dev","configurePreset":"linux-dev"},{"name":"macos-dev","configurePreset":"macos-dev"}]}"#,
        )
        .expect("write");
        let host = if cfg!(windows) {
            "win-dev"
        } else if cfg!(target_os = "macos") {
            "macos-dev"
        } else {
            "linux-dev"
        };
        let runs: Vec<String> = detect_verification(dir.path())
            .into_iter()
            .map(|c| c.run)
            .collect();
        assert_eq!(
            runs,
            vec![
                format!("cmake --preset {host} && cmake --build --preset {host}"),
                format!("ctest --preset {host} --output-on-failure"),
            ]
        );
        std::fs::write(
            dir.path().join("CMakePresets.json"),
            r#"{"version":6,"configurePresets":[{"name":"win-dev"},{"name":"linux-dev"},{"name":"macos-dev"}],
                "testPresets":[{"name":"win-dev","configurePreset":"win-dev"},{"name":"linux-dev","configurePreset":"linux-dev"},{"name":"macos-dev","configurePreset":"macos-dev"}]}"#,
        )
        .expect("write");
        let runs: Vec<String> = detect_verification(dir.path())
            .into_iter()
            .map(|c| c.run)
            .collect();
        assert_eq!(
            runs,
            vec![
                "cmake -S . -B build && cmake --build build".to_string(),
                "ctest --test-dir build --output-on-failure".to_string(),
            ],
            "a test preset without a build preset must not skip the build"
        );
        std::fs::remove_file(dir.path().join("CMakePresets.json")).expect("remove");
        let runs: Vec<String> = detect_verification(dir.path())
            .into_iter()
            .map(|c| c.run)
            .collect();
        assert_eq!(runs[0], "cmake -S . -B build && cmake --build build");
    }
}
