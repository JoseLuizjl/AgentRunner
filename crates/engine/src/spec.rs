use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

use agent_runner_core::text::normalized_hash;
use agent_runner_core::{FeatureMaturity, Priority, Project, TaskGraph, TaskStatus};
use agent_runner_store::{NewFeature, NewMilestone, NewRequirement, NewTask, Store, TaskFilter};
use serde::{Deserialize, Serialize};

use crate::{EngineError, EngineResult};

const MAX_ITEMS: usize = 2_000;

#[derive(Debug, Clone, Serialize)]
pub struct SpecMilestone {
    pub local_id: String,
    pub title: String,
    pub source_ref: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct SpecTask {
    pub local_id: String,
    pub title: String,
    pub description: Option<String>,
    pub priority: Priority,
    pub completed: bool,
    pub acceptance_criteria: Vec<String>,
    pub depends_on: Vec<String>,
    pub milestone: Option<String>,
    pub labels: Vec<String>,
    pub source_ref: String,
    pub identity: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct SpecItem {
    pub title: String,
    pub source_ref: String,
    pub identity: String,
}

#[derive(Debug, Clone, Serialize, Default)]
pub struct ParsedSpec {
    pub milestones: Vec<SpecMilestone>,
    pub tasks: Vec<SpecTask>,
    pub features: Vec<SpecItem>,
    pub requirements: Vec<SpecItem>,
    pub warnings: Vec<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Change {
    New,
    Unchanged,
}

#[derive(Debug, Clone, Serialize)]
pub struct PlannedTask {
    pub task: SpecTask,
    pub change: Change,
    pub existing_key: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct ImportPlan {
    pub sources: Vec<String>,
    pub milestones: Vec<(SpecMilestone, Change)>,
    pub tasks: Vec<PlannedTask>,
    pub features: Vec<(SpecItem, Change)>,
    pub requirements: Vec<(SpecItem, Change)>,
    pub warnings: Vec<String>,
}

impl ImportPlan {
    pub fn new_count(&self) -> usize {
        self.milestones
            .iter()
            .filter(|(_, c)| *c == Change::New)
            .count()
            + self
                .tasks
                .iter()
                .filter(|t| t.change == Change::New)
                .count()
            + self
                .features
                .iter()
                .filter(|(_, c)| *c == Change::New)
                .count()
            + self
                .requirements
                .iter()
                .filter(|(_, c)| *c == Change::New)
                .count()
    }
}

#[derive(Debug, Clone, Serialize, Default)]
pub struct ApplyReport {
    pub milestones_created: usize,
    pub tasks_created: Vec<String>,
    pub dependencies_created: usize,
    pub features_created: usize,
    pub requirements_created: usize,
}

pub fn load_sources(path: &Path, project_root: &Path) -> EngineResult<Vec<(String, String)>> {
    let is_text = |path: &Path| {
        path.extension()
            .and_then(|ext| ext.to_str())
            .is_some_and(|ext| {
                matches!(ext.to_ascii_lowercase().as_str(), "md" | "markdown" | "txt")
            })
    };
    let mut files: Vec<PathBuf> = Vec::new();
    if path.is_dir() {
        let mut stack = vec![path.to_path_buf()];
        while let Some(directory) = stack.pop() {
            for entry in std::fs::read_dir(&directory)?.flatten() {
                let entry_path = entry.path();
                let file_type = entry.file_type()?;
                if file_type.is_symlink() {
                    continue;
                }
                if file_type.is_dir() {
                    stack.push(entry_path);
                } else if is_text(&entry_path) {
                    files.push(entry_path);
                }
            }
        }
        files.sort();
    } else if path.is_file() {
        if path
            .extension()
            .is_some_and(|ext| ext.eq_ignore_ascii_case("pdf"))
        {
            return Err(EngineError::Invalid(
                "PDF import is not supported yet; convert the document to Markdown or text first"
                    .into(),
            ));
        }
        files.push(path.to_path_buf());
    } else {
        return Err(EngineError::NotFound(format!(
            "{} does not exist",
            path.display()
        )));
    }
    let root = agent_runner_config::normalize_path(project_root)
        .unwrap_or_else(|_| project_root.to_path_buf());
    let mut sources = Vec::new();
    for file in files {
        let text = std::fs::read_to_string(&file).map_err(|error| {
            EngineError::Invalid(format!("{} is not readable text: {error}", file.display()))
        })?;
        let canonical = agent_runner_config::normalize_path(&file).unwrap_or_else(|_| file.clone());
        let label = canonical
            .strip_prefix(&root)
            .map(|relative| relative.to_string_lossy().replace('\\', "/"))
            .unwrap_or_else(|_| canonical.to_string_lossy().replace('\\', "/"));
        sources.push((label, text));
    }
    Ok(sources)
}

fn fence_marker(line: &str) -> Option<(char, usize)> {
    let trimmed = line.trim_start();
    let marker = trimmed.chars().next().filter(|c| *c == '`' || *c == '~')?;
    let length = trimmed.chars().take_while(|c| *c == marker).count();
    (length >= 3).then_some((marker, length))
}

fn heading(line: &str) -> Option<(usize, String)> {
    let trimmed = line.trim_start();
    let level = trimmed.chars().take_while(|c| *c == '#').count();
    if level == 0 || level > 6 {
        return None;
    }
    let rest = trimmed[level..].trim();
    (!rest.is_empty() && trimmed.as_bytes().get(level) == Some(&b' '))
        .then(|| (level, rest.trim_end_matches('#').trim().to_string()))
}

fn checklist(line: &str) -> Option<(usize, bool, String)> {
    let indent = line
        .chars()
        .take_while(|c| *c == ' ' || *c == '\t')
        .map(|c| if c == '\t' { 4 } else { 1 })
        .sum();
    let trimmed = line.trim_start();
    let rest = trimmed
        .strip_prefix("- ")
        .or_else(|| trimmed.strip_prefix("* "))
        .or_else(|| trimmed.strip_prefix("+ "))?;
    let (done, text) = match rest.strip_prefix("[ ] ") {
        Some(text) => (false, text),
        None => (
            true,
            rest.strip_prefix("[x] ")
                .or_else(|| rest.strip_prefix("[X] "))?,
        ),
    };
    Some((indent, done, text.trim().to_string()))
}

fn bullet(line: &str) -> Option<(usize, String)> {
    let indent = line.chars().take_while(|c| *c == ' ' || *c == '\t').count();
    let trimmed = line.trim_start();
    let rest = trimmed
        .strip_prefix("- ")
        .or_else(|| trimmed.strip_prefix("* "))?;
    (!rest.starts_with('[')).then(|| (indent, rest.trim().to_string()))
}

fn is_milestone_heading(text: &str) -> bool {
    let lower = text.to_ascii_lowercase();
    [
        "phase",
        "milestone",
        "stage",
        "sprint",
        "epic",
        "release",
        "iteration",
    ]
    .iter()
    .any(|word| lower.starts_with(word) || lower.contains(&format!(" {word} ")))
}

fn extract_priority(text: &str) -> (Priority, String) {
    let markers = [
        ("(p0)", Priority::Critical),
        ("[critical]", Priority::Critical),
        ("(p1)", Priority::High),
        ("[high]", Priority::High),
        ("(p2)", Priority::Medium),
        ("[medium]", Priority::Medium),
        ("(p3)", Priority::Low),
        ("[low]", Priority::Low),
    ];
    let lower = text.to_ascii_lowercase();
    for (marker, priority) in markers {
        if let Some(index) = lower.find(marker) {
            let mut cleaned = text.to_string();
            cleaned.replace_range(index..index + marker.len(), "");
            return (
                priority,
                cleaned.split_whitespace().collect::<Vec<_>>().join(" "),
            );
        }
    }
    (Priority::Medium, text.to_string())
}

fn extract_dependencies(text: &str) -> (Vec<String>, String) {
    let lower = text.to_ascii_lowercase();
    for marker in ["(depends on:", "(depends on", "(after:", "(requires:"] {
        if let Some(start) = lower.find(marker)
            && let Some(end_rel) = lower[start..].find(')')
        {
            let inner = &text[start + marker.len()..start + end_rel];
            let dependencies = inner
                .split([',', ';'])
                .map(|part| part.trim().trim_start_matches(':').trim().to_string())
                .filter(|part| !part.is_empty())
                .collect();
            let mut cleaned = text.to_string();
            cleaned.replace_range(start..start + end_rel + 1, "");
            return (dependencies, cleaned.trim().to_string());
        }
    }
    (Vec::new(), text.to_string())
}

pub fn parse_markdown(source: &str, text: &str) -> ParsedSpec {
    let mut spec = ParsedSpec::default();
    let mut headings: Vec<(usize, String)> = Vec::new();
    let mut current_milestone: Option<String> = None;
    let mut milestone_level = usize::MAX;
    let mut last_task: Option<(usize, usize)> = None;
    let mut section_kind = "";
    let mut sections: Vec<(usize, &str)> = Vec::new();
    let mut fence: Option<(char, usize)> = None;
    for (index, line) in text.lines().enumerate() {
        let line_no = index + 1;
        if let Some((marker, length)) = fence_marker(line) {
            match fence {
                None => {
                    fence = Some((marker, length));
                    continue;
                }
                Some((open, open_length))
                    if open == marker
                        && length >= open_length
                        && line.trim().chars().all(|c| c == marker) =>
                {
                    fence = None;
                    continue;
                }
                Some(_) => continue,
            }
        }
        if fence.is_some() {
            continue;
        }
        if let Some((level, title)) = heading(line) {
            headings.retain(|(l, _)| *l < level);
            headings.push((level, title.clone()));
            last_task = None;
            let lower = title.to_ascii_lowercase();
            let own_kind = if lower.contains("acceptance") {
                "acceptance"
            } else if lower.starts_with("requirement") || lower.contains(" requirements") {
                "requirements"
            } else if lower.starts_with("feature") || lower.contains(" features") {
                "features"
            } else {
                ""
            };
            sections.retain(|(section_level, _)| *section_level < level);
            if !own_kind.is_empty() {
                sections.push((level, own_kind));
            }
            section_kind = sections.last().map(|(_, kind)| *kind).unwrap_or("");
            if level <= milestone_level {
                current_milestone = None;
                milestone_level = usize::MAX;
            }
            if is_milestone_heading(&title) {
                let local_id = format!("m{}", spec.milestones.len() + 1);
                spec.milestones.push(SpecMilestone {
                    local_id: local_id.clone(),
                    title,
                    source_ref: format!("{source}:{line_no}"),
                });
                current_milestone = Some(local_id);
                milestone_level = level;
            }
            continue;
        }
        let heading_path = headings
            .iter()
            .map(|(_, t)| t.as_str())
            .collect::<Vec<_>>()
            .join(" > ");
        if let Some((indent, done, text)) = checklist(line) {
            if let Some((task_index, task_indent)) = last_task
                && indent > task_indent
            {
                spec.tasks[task_index].acceptance_criteria.push(text);
                continue;
            }
            let (priority, without_priority) = extract_priority(&text);
            let (depends_on, title) = extract_dependencies(&without_priority);
            if title.is_empty() {
                continue;
            }
            let identity = normalized_hash(&format!("{source}\n{heading_path}\n{title}"));
            spec.tasks.push(SpecTask {
                local_id: format!("t{}", spec.tasks.len() + 1),
                title: title.chars().take(300).collect(),
                description: (!heading_path.is_empty()).then(|| format!("From: {heading_path}")),
                priority,
                completed: done,
                acceptance_criteria: Vec::new(),
                depends_on,
                milestone: current_milestone.clone(),
                labels: Vec::new(),
                source_ref: format!("{source}:{line_no}"),
                identity,
            });
            last_task = Some((spec.tasks.len() - 1, indent));
            continue;
        }
        if let Some((indent, text)) = bullet(line) {
            if let Some((task_index, task_indent)) = last_task
                && (indent > task_indent || section_kind == "acceptance")
            {
                spec.tasks[task_index].acceptance_criteria.push(text);
                continue;
            }
            let item = SpecItem {
                identity: normalized_hash(&format!("{source}\n{heading_path}\n{text}")),
                title: text.chars().take(300).collect(),
                source_ref: format!("{source}:{line_no}"),
            };
            match section_kind {
                "features" if indent == 0 => spec.features.push(item),
                "requirements" => spec.requirements.push(item),
                _ => {}
            }
        }
        if spec.tasks.len() + spec.requirements.len() + spec.features.len() > MAX_ITEMS {
            spec.warnings
                .push(format!("{source}: stopped after {MAX_ITEMS} items"));
            break;
        }
    }
    if spec.tasks.is_empty() && spec.requirements.is_empty() && spec.features.is_empty() {
        spec.warnings.push(format!(
            "{source}: no checklists, requirement or feature lists were found; use --agent <provider> to decompose unstructured text"
        ));
    }
    spec
}

pub fn merge(specs: Vec<ParsedSpec>) -> ParsedSpec {
    let mut merged = ParsedSpec::default();
    for (index, spec) in specs.into_iter().enumerate() {
        let prefix = format!("s{index}");
        let rename = |id: &str| format!("{prefix}{id}");
        let local_ids: HashSet<String> = spec.tasks.iter().map(|t| t.local_id.clone()).collect();
        merged
            .milestones
            .extend(spec.milestones.into_iter().map(|mut m| {
                m.local_id = rename(&m.local_id);
                m
            }));
        merged.tasks.extend(spec.tasks.into_iter().map(|mut t| {
            t.local_id = rename(&t.local_id);
            t.milestone = t.milestone.map(|m| rename(&m));
            t.depends_on = t
                .depends_on
                .into_iter()
                .map(|d| {
                    if local_ids.contains(&d) {
                        rename(&d)
                    } else {
                        d
                    }
                })
                .collect();
            t
        }));
        merged.features.extend(spec.features);
        merged.requirements.extend(spec.requirements);
        merged.warnings.extend(spec.warnings);
    }
    merged
}

#[derive(Debug, Deserialize)]
struct AgentPlan {
    #[serde(default)]
    milestones: Vec<AgentMilestone>,
    tasks: Vec<AgentTask>,
}

#[derive(Debug, Deserialize)]
struct AgentMilestone {
    id: String,
    title: String,
}

#[derive(Debug, Deserialize)]
struct AgentTask {
    id: String,
    title: String,
    #[serde(default)]
    description: Option<String>,
    #[serde(default)]
    priority: Option<String>,
    #[serde(default)]
    acceptance_criteria: Vec<String>,
    #[serde(default)]
    depends_on: Vec<String>,
    #[serde(default)]
    milestone: Option<String>,
    #[serde(default)]
    source: Option<String>,
}

pub const AGENT_PLAN_FENCE: &str = "agent-runner-plan";

pub const BOOTSTRAP_TEMPLATE: &str = include_str!("../prompts/project_bootstrap.md");

pub fn bootstrap_prompt(store: &Store, project: &Project) -> EngineResult<String> {
    use std::fmt::Write as _;
    let mut inventory = String::new();
    let _ = writeln!(
        inventory,
        "- Name: {} ({})",
        project.name, project.root_path
    );
    if let Some(description) = &project.description {
        let _ = writeln!(inventory, "- Detected description: {description}");
    }
    if !project.stack.is_empty() {
        let _ = writeln!(inventory, "- Detected stack: {}", project.stack.join(", "));
    }
    let components = store.list_components(project.id)?;
    if !components.is_empty() {
        let paths: Vec<String> = components
            .iter()
            .map(|c| {
                if c.path.is_empty() {
                    ".".into()
                } else {
                    c.path.clone()
                }
            })
            .collect();
        let _ = writeln!(inventory, "- Components: {}", paths.join(", "));
    }
    let documents = store.list_documents(project.id, None)?;
    if !documents.is_empty() {
        let listed: Vec<String> = documents
            .iter()
            .take(60)
            .map(|d| format!("{} ({})", d.path, d.kind))
            .collect();
        let _ = writeln!(inventory, "- Documentation: {}", listed.join(", "));
    }
    let (config, _) =
        agent_runner_config::ProjectConfig::load(Path::new(&project.root_path)).unwrap_or_default();
    if !config.verify.is_empty() {
        let commands: Vec<String> = config.verify.iter().map(|v| v.run.clone()).collect();
        let _ = writeln!(
            inventory,
            "- Verification commands: {}",
            commands.join("; ")
        );
    }
    let tasks = store.list_tasks(project.id, &TaskFilter::default())?;
    if !tasks.is_empty() {
        let _ = writeln!(inventory, "- Existing tasks (do not duplicate):");
        for task in tasks.iter().take(80) {
            let _ = writeln!(
                inventory,
                "  - {} {} [{}]",
                task.key, task.title, task.status
            );
        }
    }
    Ok(BOOTSTRAP_TEMPLATE.replace("{inventory}", inventory.trim_end()))
}

pub fn planning_prompt(project: &Project, source_label: &str, text: &str) -> String {
    format!(
        "You are helping plan work for the project \"{}\". Read the specification below and the repository as needed, but do not modify any files.\n\n\
Decompose the specification into concrete, independently verifiable tasks. Keep every requirement from the specification; do not silently drop any. \
Prefer tasks that one coding agent can finish and verify in a single session. Group them into milestones only when the specification has phases.\n\n\
Answer with exactly one fenced block:\n\n```{AGENT_PLAN_FENCE}\n{{\"milestones\": [{{\"id\": \"m1\", \"title\": \"...\"}}], \"tasks\": [{{\"id\": \"t1\", \"title\": \"...\", \"description\": \"...\", \"priority\": \"high\", \"acceptance_criteria\": [\"...\"], \"depends_on\": [\"t0\"], \"milestone\": \"m1\", \"source\": \"section or quote that this task comes from\"}}]}}\n```\n\n\
Specification ({source_label}):\n\n{text}",
        project.name
    )
}

pub fn parse_agent_plan(message: &str, source_label: &str) -> EngineResult<ParsedSpec> {
    let marker = format!("```{AGENT_PLAN_FENCE}");
    let start = message.rfind(&marker).ok_or_else(|| {
        EngineError::Invalid("the planning agent did not return an agent-runner-plan block".into())
    })?;
    let rest = &message[start + marker.len()..];
    let end = rest
        .find("```")
        .ok_or_else(|| EngineError::Invalid("the plan block is not closed".into()))?;
    let plan: AgentPlan = serde_json::from_str(rest[..end].trim())
        .map_err(|error| EngineError::Invalid(format!("the plan is not valid JSON: {error}")))?;
    if plan.tasks.is_empty() {
        return Err(EngineError::Invalid("the plan contains no tasks".into()));
    }
    if plan.tasks.len() > MAX_ITEMS {
        return Err(EngineError::Invalid(format!(
            "the plan has {} tasks; the limit is {MAX_ITEMS}",
            plan.tasks.len()
        )));
    }
    let milestone_ids: HashSet<String> = plan.milestones.iter().map(|m| m.id.clone()).collect();
    let plan_milestones: HashMap<String, String> = plan
        .milestones
        .iter()
        .map(|m| (m.id.clone(), m.title.clone()))
        .collect();
    let task_ids: HashSet<String> = plan.tasks.iter().map(|t| t.id.clone()).collect();
    if task_ids.len() != plan.tasks.len() {
        return Err(EngineError::Invalid("the plan reuses task ids".into()));
    }
    let mut spec = ParsedSpec::default();
    for milestone in &plan.milestones {
        spec.milestones.push(SpecMilestone {
            local_id: milestone.id.clone(),
            title: milestone.title.clone(),
            source_ref: format!("{source_label} (agent plan)"),
        });
    }
    for task in plan.tasks {
        if task.title.trim().is_empty() {
            spec.warnings
                .push(format!("skipped task {} without a title", task.id));
            continue;
        }
        let unknown: Vec<&String> = task
            .depends_on
            .iter()
            .filter(|d| !task_ids.contains(*d))
            .collect();
        if !unknown.is_empty() {
            spec.warnings.push(format!(
                "task {} referenced unknown dependencies {unknown:?}; they were dropped",
                task.id
            ));
        }
        let milestone = task.milestone.filter(|m| milestone_ids.contains(m));
        let priority = task
            .priority
            .and_then(|p| p.parse::<Priority>().ok())
            .unwrap_or(Priority::Medium);
        let source = task
            .source
            .map(|s| {
                format!(
                    "{source_label}: {}",
                    s.chars().take(160).collect::<String>()
                )
            })
            .unwrap_or_else(|| source_label.to_string());
        spec.tasks.push(SpecTask {
            identity: normalized_hash(&format!(
                "{source_label}\nagent\n{}\n{}",
                milestone
                    .as_ref()
                    .and_then(|id| plan_milestones.get(id))
                    .cloned()
                    .unwrap_or_default(),
                task.title
            )),
            local_id: task.id,
            title: task.title.trim().chars().take(300).collect(),
            description: task.description,
            priority,
            completed: false,
            acceptance_criteria: task.acceptance_criteria,
            depends_on: task
                .depends_on
                .into_iter()
                .filter(|d| task_ids.contains(d))
                .collect(),
            milestone,
            labels: vec!["planned".into()],
            source_ref: source,
        });
    }
    Ok(spec)
}

fn resolve_dependency(spec: &ParsedSpec, reference: &str) -> Option<String> {
    if spec.tasks.iter().any(|t| t.local_id == reference) {
        return Some(reference.to_string());
    }
    let wanted = reference.to_lowercase();
    spec.tasks
        .iter()
        .find(|t| t.title.to_lowercase() == wanted)
        .or_else(|| {
            spec.tasks
                .iter()
                .find(|t| t.title.to_lowercase().starts_with(&wanted))
        })
        .map(|t| t.local_id.clone())
}

pub fn build_plan(
    store: &Store,
    project: &Project,
    sources: Vec<String>,
    mut spec: ParsedSpec,
) -> EngineResult<ImportPlan> {
    let existing_tasks = store.list_tasks(project.id, &TaskFilter::default())?;
    let mut warnings = std::mem::take(&mut spec.warnings);
    let resolved: Vec<Vec<String>> = spec
        .tasks
        .iter()
        .map(|task| {
            task.depends_on
                .iter()
                .filter_map(|reference| match resolve_dependency(&spec, reference) {
                    Some(id) => Some(id),
                    None => {
                        if existing_tasks
                            .iter()
                            .any(|t| t.key.eq_ignore_ascii_case(reference))
                        {
                            Some(reference.to_ascii_uppercase())
                        } else {
                            warnings.push(format!(
                                "{}: dependency '{reference}' was not found",
                                task.source_ref
                            ));
                            None
                        }
                    }
                })
                .collect()
        })
        .collect();
    for (task, dependencies) in spec.tasks.iter_mut().zip(resolved) {
        task.depends_on = dependencies;
    }
    let index: HashMap<&str, i64> = spec
        .tasks
        .iter()
        .enumerate()
        .map(|(i, t)| (t.local_id.as_str(), i as i64))
        .collect();
    let edges: Vec<(i64, i64)> = spec
        .tasks
        .iter()
        .enumerate()
        .flat_map(|(i, t)| {
            t.depends_on
                .iter()
                .filter_map(|d| index.get(d.as_str()).map(|j| (i as i64, *j)))
                .collect::<Vec<_>>()
        })
        .collect();
    let graph = TaskGraph::new(0..spec.tasks.len() as i64, edges);
    if let Some(cycle) = graph.find_cycle() {
        let names: Vec<String> = cycle
            .iter()
            .filter_map(|i| spec.tasks.get(*i as usize).map(|t| t.title.clone()))
            .collect();
        return Err(EngineError::Invalid(format!(
            "the imported plan has a dependency cycle: {}",
            names.join(" -> ")
        )));
    }
    let mut seen: HashMap<String, usize> = HashMap::new();
    for task in spec.tasks.iter_mut() {
        let occurrence = seen.entry(task.identity.clone()).or_insert(0);
        *occurrence += 1;
        if *occurrence > 1 {
            task.identity = normalized_hash(&format!("{}#{}", task.identity, occurrence));
        }
    }
    let mut tasks = Vec::new();
    for task in spec.tasks {
        let existing = store
            .task_by_source_hash(project.id, &task.identity)?
            .map(|t| t.key);
        let change = if existing.is_some() {
            Change::Unchanged
        } else {
            Change::New
        };
        tasks.push(PlannedTask {
            task,
            change,
            existing_key: existing,
        });
    }
    let mut milestones = Vec::new();
    for milestone in spec.milestones {
        let change = if store
            .milestone_by_source(project.id, &milestone_identity(&milestone))?
            .is_some()
        {
            Change::Unchanged
        } else {
            Change::New
        };
        milestones.push((milestone, change));
    }
    let mut features = Vec::new();
    for feature in spec.features {
        let change = if store
            .feature_by_source(project.id, &feature.identity)?
            .is_some()
        {
            Change::Unchanged
        } else {
            Change::New
        };
        features.push((feature, change));
    }
    let mut requirements = Vec::new();
    for requirement in spec.requirements {
        let change = if store
            .requirement_by_hash(project.id, &requirement.identity)?
            .is_some()
        {
            Change::Unchanged
        } else {
            Change::New
        };
        requirements.push((requirement, change));
    }
    Ok(ImportPlan {
        sources,
        milestones,
        tasks,
        features,
        requirements,
        warnings,
    })
}

fn milestone_identity(milestone: &SpecMilestone) -> String {
    format!(
        "{}#{}",
        milestone.source_ref.split(':').next().unwrap_or(""),
        normalized_hash(&milestone.title)
    )
}

pub fn apply(store: &mut Store, project: &Project, plan: &ImportPlan) -> EngineResult<ApplyReport> {
    let mut report = ApplyReport::default();
    let mut milestone_ids: HashMap<String, i64> = HashMap::new();
    for (milestone, _) in &plan.milestones {
        let identity = milestone_identity(milestone);
        let id = match store.milestone_by_source(project.id, &identity)? {
            Some(existing) => existing.id,
            None => {
                report.milestones_created += 1;
                store
                    .create_milestone(
                        project.id,
                        &NewMilestone {
                            title: milestone.title.clone(),
                            description: Some(format!("Imported from {}", milestone.source_ref)),
                            key: None,
                            source_ref: Some(identity),
                        },
                    )?
                    .id
            }
        };
        milestone_ids.insert(milestone.local_id.clone(), id);
    }
    let mut task_ids: HashMap<String, i64> = HashMap::new();
    let mut created_ids: HashSet<i64> = HashSet::new();
    for planned in &plan.tasks {
        let task = &planned.task;
        let id = match store.task_by_source_hash(project.id, &task.identity)? {
            Some(existing) => existing.id,
            None => {
                let mut new_task = NewTask::titled(task.title.clone());
                new_task.description = task.description.clone();
                new_task.priority = task.priority;
                new_task.acceptance_criteria = task.acceptance_criteria.clone();
                new_task.labels = task.labels.clone();
                new_task.source_refs = vec![task.source_ref.clone()];
                new_task.source_hash = Some(task.identity.clone());
                new_task.milestone_id = task
                    .milestone
                    .as_ref()
                    .and_then(|m| milestone_ids.get(m).copied());
                new_task.status = if task.completed {
                    TaskStatus::Completed
                } else {
                    TaskStatus::Pending
                };
                let created = store.create_task(project.id, &new_task)?;
                report.tasks_created.push(created.key.clone());
                created_ids.insert(created.id);
                created.id
            }
        };
        task_ids.insert(task.local_id.clone(), id);
    }
    let existing_dependencies: HashSet<(i64, i64)> =
        store.dependencies(project.id)?.into_iter().collect();
    for planned in &plan.tasks {
        let Some(&task_id) = task_ids.get(&planned.task.local_id) else {
            continue;
        };
        if !created_ids.contains(&task_id) {
            continue;
        }
        for dependency in &planned.task.depends_on {
            let dependency_id = match task_ids.get(dependency) {
                Some(id) => *id,
                None => match store.task_by_key(project.id, dependency) {
                    Ok(task) => task.id,
                    Err(_) => continue,
                },
            };
            if existing_dependencies.contains(&(task_id, dependency_id)) {
                continue;
            }
            store.add_dependency(task_id, dependency_id)?;
            report.dependencies_created += 1;
        }
    }
    for (feature, change) in &plan.features {
        if *change == Change::New {
            store.create_feature(
                project.id,
                &NewFeature {
                    title: feature.title.clone(),
                    description: Some(format!("Imported from {}", feature.source_ref)),
                    maturity: FeatureMaturity::Planned,
                    milestone_id: None,
                    source_ref: Some(feature.identity.clone()),
                },
            )?;
            report.features_created += 1;
        }
    }
    for (requirement, change) in &plan.requirements {
        if *change == Change::New {
            store.create_requirement(
                project.id,
                &NewRequirement {
                    title: requirement.title.clone(),
                    body: None,
                    feature_id: None,
                    source_ref: Some(requirement.source_ref.clone()),
                    content_hash: requirement.identity.clone(),
                },
            )?;
            report.requirements_created += 1;
        }
    }
    Ok(report)
}

#[cfg(test)]
mod tests {
    use super::*;
    use agent_runner_store::NewProject;

    const SPEC: &str = "# Shop\n\n## Features\n\n- Catalog browsing\n- Checkout\n\n## Requirements\n\n- Prices include tax\n\n## Phase 1: Foundation\n\n- [ ] Set up database (P0)\n  - [ ] Migrations run on start\n- [x] Choose framework\n\n## Phase 2: Catalog\n\n- [ ] Product list (depends on: Set up database)\n- [ ] Product search [low]\n\n```\n- [ ] not a task inside code\n```\n";

    #[test]
    fn parses_structure_deterministically() {
        let spec = parse_markdown("SPEC.md", SPEC);
        assert_eq!(spec.milestones.len(), 2);
        assert_eq!(spec.tasks.len(), 4);
        assert_eq!(spec.features.len(), 2);
        assert_eq!(spec.requirements.len(), 1);
        let database = &spec.tasks[0];
        assert_eq!(database.title, "Set up database");
        assert_eq!(database.priority, Priority::Critical);
        assert_eq!(
            database.acceptance_criteria,
            vec!["Migrations run on start".to_string()]
        );
        assert_eq!(database.source_ref, "SPEC.md:14");
        assert!(spec.tasks[1].completed);
        assert_eq!(
            spec.tasks[2].depends_on,
            vec!["Set up database".to_string()]
        );
        assert_eq!(spec.tasks[2].milestone.as_deref(), Some("m2"));
        assert_eq!(spec.tasks[3].priority, Priority::Low);
    }

    #[test]
    fn import_is_incremental_and_preserves_existing_work() {
        let mut store = Store::open_in_memory().expect("store");
        let project = store
            .insert_project(&NewProject {
                name: "Shop".into(),
                root_path: "/shop".into(),
                ..NewProject::default()
            })
            .expect("project");
        let plan = build_plan(
            &store,
            &project,
            vec!["SPEC.md".into()],
            parse_markdown("SPEC.md", SPEC),
        )
        .expect("plan");
        assert_eq!(
            plan.tasks
                .iter()
                .filter(|t| t.change == Change::New)
                .count(),
            4
        );
        let report = apply(&mut store, &project, &plan).expect("apply");
        assert_eq!(report.tasks_created.len(), 4);
        assert_eq!(report.dependencies_created, 1);
        let first = store.task_by_key(project.id, "SHO-1").expect("task");
        store
            .update_task(
                first.id,
                &agent_runner_store::TaskPatch {
                    title: Some("Set up Postgres".into()),
                    ..Default::default()
                },
            )
            .expect("edit");
        let edited = format!("{SPEC}\n## Phase 3: Launch\n\n- [ ] Go live\n");
        let plan = build_plan(
            &store,
            &project,
            vec!["SPEC.md".into()],
            parse_markdown("SPEC.md", &edited),
        )
        .expect("plan");
        assert_eq!(
            plan.tasks
                .iter()
                .filter(|t| t.change == Change::New)
                .count(),
            1
        );
        let report = apply(&mut store, &project, &plan).expect("apply");
        assert_eq!(report.tasks_created.len(), 1);
        assert_eq!(report.features_created, 0);
        assert_eq!(store.task(first.id).expect("task").title, "Set up Postgres");
        assert_eq!(
            store
                .list_tasks(project.id, &TaskFilter::default())
                .expect("tasks")
                .len(),
            5
        );
    }

    #[test]
    fn agent_plans_are_validated() {
        let mut store = Store::open_in_memory().expect("store");
        let project = store
            .insert_project(&NewProject {
                name: "Plan".into(),
                root_path: "/plan".into(),
                ..NewProject::default()
            })
            .expect("project");
        let message = "Here is the plan.\n```agent-runner-plan\n{\"tasks\":[{\"id\":\"a\",\"title\":\"A\",\"depends_on\":[\"b\"]},{\"id\":\"b\",\"title\":\"B\",\"depends_on\":[\"a\"]}]}\n```";
        let spec = parse_agent_plan(message, "PROMPT.md").expect("parse");
        assert!(build_plan(&store, &project, vec![], spec).is_err());
        let ok = "```agent-runner-plan\n{\"tasks\":[{\"id\":\"a\",\"title\":\"A\"},{\"id\":\"b\",\"title\":\"B\",\"depends_on\":[\"a\",\"zzz\"],\"priority\":\"high\"}]}\n```";
        let spec = parse_agent_plan(ok, "PROMPT.md").expect("parse");
        assert_eq!(spec.warnings.len(), 1);
        let plan = build_plan(&store, &project, vec![], spec).expect("plan");
        let report = apply(&mut store, &project, &plan).expect("apply");
        assert_eq!(report.dependencies_created, 1);
        assert!(parse_agent_plan("no block here", "x").is_err());
    }

    #[test]
    fn duplicate_titles_stay_distinct_and_removed_dependencies_stay_removed() {
        let mut store = Store::open_in_memory().expect("store");
        let project = store
            .insert_project(&NewProject {
                name: "Dup".into(),
                root_path: "/dup".into(),
                ..NewProject::default()
            })
            .expect("project");
        let text = "## Phase 1: A

- [ ] Add tests
- [ ] Ship (depends on: Add tests)

## Phase 2: B

- [ ] Add tests
- [ ] Add tests
";
        let plan =
            build_plan(&store, &project, vec![], parse_markdown("SPEC.md", text)).expect("plan");
        let report = apply(&mut store, &project, &plan).expect("apply");
        assert_eq!(report.tasks_created.len(), 4);
        let ship = store.task_by_key(project.id, "DUP-2").expect("ship");
        let dependency = store.task_by_key(project.id, "DUP-1").expect("dep");
        assert!(
            store
                .remove_dependency(ship.id, dependency.id)
                .expect("remove")
        );
        let again =
            build_plan(&store, &project, vec![], parse_markdown("SPEC.md", text)).expect("plan");
        let report = apply(&mut store, &project, &again).expect("apply");
        assert_eq!(report.tasks_created.len(), 0);
        assert_eq!(report.dependencies_created, 0);
        assert!(store.dependencies(project.id).expect("deps").is_empty());

        let agent = "```agent-runner-plan
{\"milestones\":[{\"id\":\"m1\",\"title\":\"One\"},{\"id\":\"m2\",\"title\":\"Two\"}],\"tasks\":[{\"id\":\"a\",\"title\":\"Write docs\",\"milestone\":\"m1\"},{\"id\":\"b\",\"title\":\"Write docs\",\"milestone\":\"m2\"}]}
```";
        let plan = build_plan(
            &store,
            &project,
            vec![],
            parse_agent_plan(agent, "PROMPT.md").expect("parse"),
        )
        .expect("plan");
        assert_eq!(
            apply(&mut store, &project, &plan)
                .expect("apply")
                .tasks_created
                .len(),
            2
        );
    }

    #[test]
    fn nested_sections_and_fences_are_respected() {
        let text = "## Requirements

### Security

- Encrypt stored credentials

## Notes

- not a requirement

~~~
- [ ] tilde example
~~~

````md
```
- [ ] inner example
```
- [ ] still an example
````

- [ ] Real task
";
        let spec = parse_markdown("SPEC.md", text);
        let requirements: Vec<&str> = spec.requirements.iter().map(|r| r.title.as_str()).collect();
        assert_eq!(requirements, vec!["Encrypt stored credentials"]);
        let tasks: Vec<&str> = spec.tasks.iter().map(|t| t.title.as_str()).collect();
        assert_eq!(tasks, vec!["Real task"]);
    }
}
