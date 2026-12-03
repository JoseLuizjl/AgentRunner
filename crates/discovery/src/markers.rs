use std::collections::BTreeSet;
use std::path::Path;

use agent_runner_core::ProjectProfile;

use crate::walk::list_files;

const MANIFESTS: &[&str] = &[
    "Cargo.toml",
    "package.json",
    "deno.json",
    "pyproject.toml",
    "setup.py",
    "requirements.txt",
    "go.mod",
    "pom.xml",
    "build.gradle",
    "build.gradle.kts",
    "CMakeLists.txt",
    "meson.build",
    "project.godot",
    "pubspec.yaml",
    "Package.swift",
    "composer.json",
    "Gemfile",
    "mix.exs",
    "build.zig",
];

const MANIFEST_EXTENSIONS: &[&str] = &["sln", "csproj", "fsproj", "uproject", "xcodeproj"];

pub fn has_strong_marker(directory: &Path) -> bool {
    if directory.join(".git").exists()
        || directory
            .join(".agent-runner")
            .join("project.toml")
            .is_file()
        || directory
            .join("ProjectSettings")
            .join("ProjectVersion.txt")
            .is_file()
    {
        return true;
    }
    if MANIFESTS.iter().any(|name| directory.join(name).is_file()) {
        return true;
    }
    list_files(directory).iter().any(|file| {
        file.extension()
            .and_then(|ext| ext.to_str())
            .is_some_and(|ext| MANIFEST_EXTENSIONS.contains(&ext))
    })
}

pub fn has_documentation_marker(directory: &Path) -> bool {
    let readme = list_files(directory).iter().any(|file| {
        file.file_name()
            .and_then(|name| name.to_str())
            .is_some_and(|name| name.to_ascii_lowercase().starts_with("readme"))
    });
    readme && (directory.join("docs").is_dir() || directory.join("GUIDE").is_dir())
}

fn read_small(path: &Path) -> Option<String> {
    let metadata = std::fs::metadata(path).ok()?;
    if metadata.len() > 1024 * 1024 {
        return None;
    }
    std::fs::read_to_string(path).ok()
}

#[derive(Debug, Default)]
pub struct Detection {
    pub stack: BTreeSet<String>,
    pub profiles: BTreeSet<ProjectProfile>,
    pub manifest_description: Option<String>,
}

impl Detection {
    fn add(&mut self, technologies: &[&str]) {
        for technology in technologies {
            self.stack.insert((*technology).to_string());
        }
    }
}

fn json_dependencies(text: &str) -> (BTreeSet<String>, Option<String>, bool) {
    let Ok(value) = serde_json::from_str::<serde_json::Value>(text) else {
        return (BTreeSet::new(), None, false);
    };
    let mut names = BTreeSet::new();
    for section in ["dependencies", "devDependencies", "peerDependencies"] {
        if let Some(map) = value.get(section).and_then(|section| section.as_object()) {
            names.extend(map.keys().cloned());
        }
    }
    let description = value
        .get("description")
        .and_then(|description| description.as_str())
        .map(str::to_string)
        .filter(|description| !description.trim().is_empty());
    let has_bin = value.get("bin").is_some();
    (names, description, has_bin)
}

fn toml_description(text: &str) -> Option<String> {
    text.lines()
        .map(str::trim)
        .find_map(|line| line.strip_prefix("description"))
        .and_then(|rest| rest.trim_start().strip_prefix('='))
        .map(|value| value.trim().trim_matches('"').to_string())
        .filter(|value| !value.is_empty())
}

pub fn detect(directory: &Path) -> Detection {
    let mut detection = Detection::default();
    let file = |name: &str| directory.join(name);

    if let Some(text) = read_small(&file("Cargo.toml")) {
        detection.add(&["rust"]);
        detection.manifest_description = toml_description(&text);
        let lower = text.to_ascii_lowercase();
        if lower.contains("tauri") {
            detection.add(&["tauri"]);
            detection.profiles.insert(ProjectProfile::Desktop);
        }
        if lower.contains("bevy") {
            detection.add(&["bevy"]);
            detection.profiles.insert(ProjectProfile::Game);
        }
        if lower.contains("axum") || lower.contains("actix") || lower.contains("rocket") {
            detection.profiles.insert(ProjectProfile::Backend);
        }
        if lower.contains("clap") || directory.join("src").join("main.rs").is_file() {
            detection.profiles.insert(ProjectProfile::Cli);
        } else if directory.join("src").join("lib.rs").is_file() {
            detection.profiles.insert(ProjectProfile::Library);
        }
    }

    if let Some(text) = read_small(&file("package.json")) {
        detection.add(&["node"]);
        let (dependencies, description, has_bin) = json_dependencies(&text);
        if detection.manifest_description.is_none() {
            detection.manifest_description = description;
        }
        if dependencies.contains("typescript") || file("tsconfig.json").is_file() {
            detection.add(&["typescript"]);
        }
        let has = |name: &str| dependencies.contains(name);
        for (dependency, technology) in [
            ("react", "react"),
            ("next", "next.js"),
            ("vue", "vue"),
            ("svelte", "svelte"),
            ("@angular/core", "angular"),
            ("vite", "vite"),
            ("electron", "electron"),
            ("express", "express"),
            ("@nestjs/core", "nestjs"),
            ("react-native", "react-native"),
            ("expo", "expo"),
            ("@tauri-apps/api", "tauri"),
            ("astro", "astro"),
        ] {
            if has(dependency) {
                detection.add(&[technology]);
            }
        }
        if has("electron") || has("@tauri-apps/api") {
            detection.profiles.insert(ProjectProfile::Desktop);
        }
        if has("react-native") || has("expo") {
            detection.profiles.insert(ProjectProfile::Mobile);
        }
        if has("next") || has("react") || has("vue") || has("svelte") || has("@angular/core") {
            detection.profiles.insert(ProjectProfile::WebApp);
        }
        if has("astro") {
            detection.profiles.insert(ProjectProfile::Website);
        }
        if has("express") || has("@nestjs/core") || has("fastify") || has("hono") {
            detection.profiles.insert(ProjectProfile::Backend);
        }
        if has_bin {
            detection.profiles.insert(ProjectProfile::Cli);
        }
    }

    let python_manifest = ["pyproject.toml", "setup.py", "requirements.txt"]
        .iter()
        .filter_map(|name| read_small(&file(name)))
        .collect::<Vec<_>>()
        .join("\n")
        .to_ascii_lowercase();
    if !python_manifest.is_empty() {
        detection.add(&["python"]);
        if detection.manifest_description.is_none() {
            detection.manifest_description =
                read_small(&file("pyproject.toml")).and_then(|text| toml_description(&text));
        }
        if [
            "torch",
            "tensorflow",
            "scikit-learn",
            "transformers",
            "jax",
            "keras",
        ]
        .iter()
        .any(|name| python_manifest.contains(name))
        {
            detection.profiles.insert(ProjectProfile::AiMl);
        }
        for (name, technology) in [
            ("django", "django"),
            ("flask", "flask"),
            ("fastapi", "fastapi"),
        ] {
            if python_manifest.contains(name) {
                detection.add(&[technology]);
                detection.profiles.insert(ProjectProfile::Backend);
            }
        }
    }

    if file("go.mod").is_file() {
        detection.add(&["go"]);
    }
    if file("pom.xml").is_file() {
        detection.add(&["java", "maven"]);
    }
    if file("build.gradle").is_file() || file("build.gradle.kts").is_file() {
        detection.add(&["gradle"]);
        if file("app")
            .join("src")
            .join("main")
            .join("AndroidManifest.xml")
            .is_file()
            || file("src")
                .join("main")
                .join("AndroidManifest.xml")
                .is_file()
        {
            detection.add(&["android"]);
            detection.profiles.insert(ProjectProfile::Mobile);
        }
    }
    if file("CMakeLists.txt").is_file() || file("meson.build").is_file() {
        detection.add(&["c/c++"]);
        let build = std::fs::read_to_string(file("CMakeLists.txt"))
            .or_else(|_| std::fs::read_to_string(file("meson.build")))
            .unwrap_or_default()
            .to_ascii_lowercase();
        let graphics = [
            "vulkan", "opengl", "glfw", "sdl2", "sdl3", "directx", "d3d12", "metal",
        ]
        .iter()
        .any(|library| build.contains(library));
        if graphics {
            if file("engine").is_dir() || build.contains("engine") {
                detection.profiles.insert(ProjectProfile::GameEngine);
            } else {
                detection.profiles.insert(ProjectProfile::Graphics);
            }
        }
    }
    if file("project.godot").is_file() {
        detection.add(&["godot"]);
        detection.profiles.insert(ProjectProfile::Game);
    }
    if file("ProjectSettings").join("ProjectVersion.txt").is_file() {
        detection.add(&["unity"]);
        detection.profiles.insert(ProjectProfile::Game);
    }
    if file("pubspec.yaml").is_file() {
        detection.add(&["flutter"]);
        detection.profiles.insert(ProjectProfile::Mobile);
    }
    if file("Package.swift").is_file() {
        detection.add(&["swift"]);
    }
    if file("composer.json").is_file() {
        detection.add(&["php"]);
    }
    if file("Gemfile").is_file() {
        detection.add(&["ruby"]);
    }
    if file("mix.exs").is_file() {
        detection.add(&["elixir"]);
    }
    if file("build.zig").is_file() {
        detection.add(&["zig"]);
    }
    if file("Dockerfile").is_file()
        || file("docker-compose.yml").is_file()
        || file("compose.yaml").is_file()
    {
        detection.add(&["docker"]);
    }
    for path in list_files(directory) {
        match path.extension().and_then(|ext| ext.to_str()) {
            Some("sln" | "csproj" | "fsproj") => detection.add(&["dotnet"]),
            Some("uproject") => {
                detection.add(&["unreal"]);
                detection.profiles.insert(ProjectProfile::Game);
            }
            _ => {}
        }
    }
    detection
}

pub fn readme_summary(directory: &Path) -> Option<String> {
    let readme = list_files(directory).into_iter().find(|file| {
        file.file_name()
            .and_then(|name| name.to_str())
            .is_some_and(|name| {
                let lower = name.to_ascii_lowercase();
                lower == "readme.md" || lower == "readme" || lower == "readme.txt"
            })
    })?;
    let text = read_small(&readme)?;
    let mut paragraph = Vec::new();
    let mut in_code = false;
    for line in text.lines() {
        let trimmed = line.trim();
        if trimmed.starts_with("```") {
            in_code = !in_code;
            continue;
        }
        if in_code {
            continue;
        }
        let is_noise = trimmed.starts_with('#')
            || trimmed.starts_with("![")
            || trimmed.starts_with("[![")
            || trimmed.starts_with('<')
            || trimmed.starts_with("---")
            || trimmed.starts_with('|')
            || trimmed.starts_with('>');
        if trimmed.is_empty() || is_noise {
            if !paragraph.is_empty() {
                break;
            }
            continue;
        }
        paragraph.push(trimmed.to_string());
    }
    let summary = paragraph.join(" ");
    let cleaned: String = summary.replace(['*', '`', '_'], "");
    if cleaned.trim().len() < 8 {
        return None;
    }
    let mut result: String = cleaned.chars().take(280).collect();
    if cleaned.chars().count() > 280 {
        result.push('…');
    }
    Some(result)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detects_web_app_with_typescript() {
        let dir = tempfile::tempdir().expect("tempdir");
        std::fs::write(
            dir.path().join("package.json"),
            r#"{"description":"Shop front","dependencies":{"react":"19","vite":"7"},"devDependencies":{"typescript":"5"}}"#,
        )
        .expect("write");
        let detection = detect(dir.path());
        assert!(detection.stack.contains("typescript"));
        assert!(detection.stack.contains("react"));
        assert!(detection.profiles.contains(&ProjectProfile::WebApp));
        assert_eq!(
            detection.manifest_description.as_deref(),
            Some("Shop front")
        );
    }

    #[test]
    fn detects_rust_cli_and_godot_game() {
        let dir = tempfile::tempdir().expect("tempdir");
        std::fs::write(
            dir.path().join("Cargo.toml"),
            "[package]\nname = \"x\"\ndescription = \"A tool\"\n[dependencies]\nclap = \"4\"\n",
        )
        .expect("write");
        std::fs::write(dir.path().join("project.godot"), "").expect("write");
        let detection = detect(dir.path());
        assert!(detection.profiles.contains(&ProjectProfile::Cli));
        assert!(detection.profiles.contains(&ProjectProfile::Game));
        assert_eq!(detection.manifest_description.as_deref(), Some("A tool"));
    }

    #[test]
    fn detects_graphics_and_engine_profiles_from_cmake() {
        let dir = tempfile::tempdir().expect("tempdir");
        std::fs::write(
            dir.path().join("CMakeLists.txt"),
            "project(Viewer)
find_package(Vulkan REQUIRED)
",
        )
        .expect("write");
        let viewer = detect(dir.path());
        assert!(viewer.profiles.contains(&ProjectProfile::Graphics));
        assert!(!viewer.profiles.contains(&ProjectProfile::GameEngine));
        std::fs::create_dir(dir.path().join("engine")).expect("mkdir");
        let engine = detect(dir.path());
        assert!(engine.profiles.contains(&ProjectProfile::GameEngine));
        std::fs::write(
            dir.path().join("CMakeLists.txt"),
            "project(Tool)
",
        )
        .expect("write");
        assert!(detect(dir.path()).profiles.is_empty());
    }

    #[test]
    fn summarizes_readme_skipping_badges_and_code() {
        let dir = tempfile::tempdir().expect("tempdir");
        std::fs::write(
            dir.path().join("README.md"),
            "# Title\n\n[![ci](x)](y)\n\n```sh\nnpm i\n```\n\nA **fast** tool for\norganizing projects.\n\nMore text.",
        )
        .expect("write");
        assert_eq!(
            readme_summary(dir.path()).as_deref(),
            Some("A fast tool for organizing projects.")
        );
    }
}
