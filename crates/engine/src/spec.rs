use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

use agent_runner_core::text::normalized_hash;
use agent_runner_core::{FeatureMaturity, Priority, Project, TaskGraph, TaskStatus};
use agent_runner_store::{NewFeature, NewMilestone, NewRequirement, NewTask, Store, TaskFilter};
use serde::{Deserialize, Serialize};

use crate::{EngineError, EngineResult};

const MAX_ITEMS: usize = 2_000;
const UNSTRUCTURED: &str = "no checklists, task tables, requirement or feature lists were found; use --agent <provider> to decompose unstructured text";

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

#[derive(Debug, Default)]
pub struct LoadedSources {
    pub sources: Vec<(String, String)>,
    pub warnings: Vec<String>,
}

fn is_pdf(path: &Path) -> bool {
    path.extension()
        .is_some_and(|ext| ext.eq_ignore_ascii_case("pdf"))
}

pub fn read_pdf_text(path: &Path) -> EngineResult<String> {
    let bytes = std::fs::read(path)?;
    let extracted = std::panic::catch_unwind(|| pdf_extract::extract_text_from_mem(&bytes));
    let text = match extracted {
        Ok(Ok(text)) => text,
        Ok(Err(error)) => {
            return Err(EngineError::Invalid(format!(
                "{} could not be read as a PDF: {error}",
                path.display()
            )));
        }
        Err(_) => {
            return Err(EngineError::Invalid(format!(
                "{} could not be read as a PDF: the parser failed on this file",
                path.display()
            )));
        }
    };
    let text = text.replace('\u{c}', "\n\n");
    if text.chars().filter(|c| !c.is_whitespace()).count() < 20 {
        return Err(EngineError::Invalid(format!(
            "{} has no extractable text; it is probably a scanned image. Run OCR on it or export it as text first",
            path.display()
        )));
    }
    Ok(text)
}

pub fn load_sources(path: &Path, project_root: &Path) -> EngineResult<LoadedSources> {
    let is_text = |path: &Path| {
        path.extension()
            .and_then(|ext| ext.to_str())
            .is_some_and(|ext| {
                matches!(
                    ext.to_ascii_lowercase().as_str(),
                    "md" | "markdown" | "txt" | "pdf"
                )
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
        files.push(path.to_path_buf());
    } else {
        return Err(EngineError::NotFound(format!(
            "{} does not exist",
            path.display()
        )));
    }
    let root = agent_runner_config::normalize_path(project_root)
        .unwrap_or_else(|_| project_root.to_path_buf());
    let single = files.len() == 1 && path.is_file();
    let mut loaded = LoadedSources::default();
    for file in files {
        let text = if is_pdf(&file) {
            match read_pdf_text(&file) {
                Ok(text) => text,
                Err(error) if !single => {
                    loaded.warnings.push(error.to_string());
                    continue;
                }
                Err(error) => return Err(error),
            }
        } else {
            std::fs::read_to_string(&file).map_err(|error| {
                EngineError::Invalid(format!("{} is not readable text: {error}", file.display()))
            })?
        };
        let canonical = agent_runner_config::normalize_path(&file).unwrap_or_else(|_| file.clone());
        let label = canonical
            .strip_prefix(&root)
            .map(|relative| relative.to_string_lossy().replace('\\', "/"))
            .unwrap_or_else(|_| canonical.to_string_lossy().replace('\\', "/"));
        loaded.sources.push((label, text));
    }
    Ok(loaded)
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

fn table_cells(line: &str) -> Option<Vec<String>> {
    let trimmed = line.trim();
    if !trimmed.starts_with('|') {
        return None;
    }
    let mut cells = Vec::new();
    let mut current = String::new();
    let mut chars = trimmed.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '\\' if chars.peek() == Some(&'|') => {
                current.push('|');
                chars.next();
            }
            '|' => cells.push(std::mem::take(&mut current).trim().to_string()),
            _ => current.push(c),
        }
    }
    if !current.trim().is_empty() {
        cells.push(current.trim().to_string());
    }
    if cells.first().is_some_and(String::is_empty) {
        cells.remove(0);
    }
    Some(cells)
}

fn is_separator_row(cells: &[String]) -> bool {
    !cells.is_empty()
        && cells.iter().all(|cell| {
            let cell = cell.trim().trim_matches(':');
            !cell.is_empty() && cell.chars().all(|c| c == '-')
        })
}

fn plain_text(cell: &str) -> String {
    let mut out = String::new();
    let mut rest = cell;
    while let Some(start) = rest.find('[') {
        out.push_str(&rest[..start]);
        let after = &rest[start + 1..];
        match (after.find("]("), after.find(']')) {
            (Some(close), Some(first_close)) if close == first_close => {
                out.push_str(&after[..close]);
                let link = &after[close + 2..];
                rest = link.find(')').map_or("", |end| &link[end + 1..]);
            }
            _ => {
                out.push('[');
                rest = after;
            }
        }
    }
    out.push_str(rest);
    out.replace("**", "")
        .replace('`', "")
        .replace("<br>", " ")
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

struct TaskTable {
    task: usize,
    id: Option<usize>,
    depends: Option<usize>,
    acceptance: Option<usize>,
    priority: Option<usize>,
    status: Option<usize>,
    details: Vec<(usize, String)>,
    row_ids: HashMap<String, String>,
    first_task: usize,
}

impl TaskTable {
    fn from_header(header: &[String], first_task: usize) -> Option<TaskTable> {
        let lower: Vec<String> = header
            .iter()
            .map(|cell| plain_text(cell).to_lowercase())
            .collect();
        let is_id = |cell: &str| {
            matches!(cell, "id" | "#" | "key" | "ref" | "ticket") || cell.ends_with(" id")
        };
        let id = lower.iter().position(|cell| is_id(cell));
        let task = lower
            .iter()
            .enumerate()
            .filter(|(index, cell)| Some(*index) != id && !is_id(cell))
            .find(|(_, cell)| matches!(cell.as_str(), "title" | "task" | "name"))
            .or_else(|| {
                lower.iter().enumerate().find(|(index, cell)| {
                    Some(*index) != id
                        && !is_id(cell)
                        && (cell.starts_with("task") || cell.starts_with("work item"))
                })
            })
            .map(|(index, _)| index)?;
        let find = |test: &dyn Fn(&str) -> bool| {
            lower
                .iter()
                .enumerate()
                .position(|(index, cell)| index != task && Some(index) != id && test(cell))
        };
        let depends = find(&|cell| {
            cell.contains("depend")
                || cell.contains("prereq")
                || cell.contains("blocked by")
                || cell == "after"
        });
        let acceptance = find(&|cell| {
            cell.contains("acceptance")
                || cell.contains("definition of done")
                || cell == "done when"
        });
        let priority = find(&|cell| cell.starts_with("priority"));
        let status = find(&|cell| cell == "status" || cell == "state" || cell == "done");
        let known = [Some(task), id, depends, acceptance, priority, status];
        let details = header
            .iter()
            .enumerate()
            .filter(|(index, _)| !known.contains(&Some(*index)))
            .map(|(index, name)| (index, plain_text(name)))
            .collect();
        Some(TaskTable {
            task,
            id,
            depends,
            acceptance,
            priority,
            status,
            details,
            row_ids: HashMap::new(),
            first_task,
        })
    }

    fn finish(&self, spec: &mut ParsedSpec) {
        for task in spec.tasks.iter_mut().skip(self.first_task) {
            for dependency in task.depends_on.iter_mut() {
                if let Some(local) = self.row_ids.get(&dependency.to_lowercase()) {
                    *dependency = local.clone();
                }
            }
        }
    }
}

fn table_priority(cell: &str) -> Priority {
    match cell.trim().to_lowercase().as_str() {
        "p0" | "critical" | "blocker" | "urgent" | "highest" => Priority::Critical,
        "p1" | "high" => Priority::High,
        "p3" | "p4" | "low" | "lowest" | "minor" | "nice to have" => Priority::Low,
        _ => Priority::Medium,
    }
}

fn split_references(cell: &str) -> Vec<String> {
    plain_text(cell)
        .split([',', ';'])
        .flat_map(|part| part.split(" and "))
        .map(|part| part.trim().trim_end_matches('.').to_string())
        .filter(|part| {
            let lower = part.to_lowercase();
            !part.is_empty()
                && !matches!(
                    lower.as_str(),
                    "-" | "—" | "–" | "none" | "n/a" | "checkout" | "nothing"
                )
        })
        .collect()
}

fn split_criteria(cell: &str) -> Vec<String> {
    plain_text(cell)
        .split(". ")
        .map(|part| part.trim().trim_end_matches('.').to_string())
        .filter(|part| !part.is_empty())
        .collect()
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
    let mut table: Option<TaskTable> = None;
    let mut table_header: Option<Vec<String>> = None;
    for (index, line) in text.lines().enumerate() {
        let line_no = index + 1;
        let cells = if fence.is_none() {
            table_cells(line)
        } else {
            None
        };
        if cells.is_none() {
            if let Some(finished) = table.take() {
                finished.finish(&mut spec);
            }
            table_header = None;
        }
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
        if let Some(cells) = cells {
            if let Some(header) = table_header.take()
                && is_separator_row(&cells)
            {
                table = TaskTable::from_header(&header, spec.tasks.len());
                continue;
            }
            let Some(active) = table.as_mut() else {
                table_header = Some(cells);
                continue;
            };
            let cell = |index: Option<usize>| {
                index
                    .and_then(|i| cells.get(i))
                    .map(|c| plain_text(c))
                    .filter(|c| !c.is_empty())
            };
            let Some(task_text) = cell(Some(active.task)) else {
                continue;
            };
            let row_id = cell(active.id);
            let heading_path = headings
                .iter()
                .map(|(_, t)| t.as_str())
                .collect::<Vec<_>>()
                .join(" > ");
            let title = match &row_id {
                Some(id) => format!("{id}: {task_text}"),
                None => task_text.clone(),
            };
            let mut description = Vec::new();
            if !heading_path.is_empty() {
                description.push(format!("From: {heading_path}"));
            }
            if title.chars().count() > 160 {
                description.push(task_text.clone());
            }
            for (index, name) in &active.details {
                if let Some(value) = cell(Some(*index)) {
                    description.push(format!("{name}: {value}"));
                }
            }
            let priority = cell(active.priority)
                .map(|p| table_priority(&p))
                .unwrap_or(Priority::Medium);
            let completed = cell(active.status).is_some_and(|s| {
                matches!(
                    s.to_lowercase().as_str(),
                    "done" | "complete" | "completed" | "x" | "✓" | "✅"
                )
            });
            let local_id = format!("t{}", spec.tasks.len() + 1);
            if let Some(id) = &row_id {
                active.row_ids.insert(id.to_lowercase(), local_id.clone());
            }
            let identity_key = row_id.clone().unwrap_or_else(|| task_text.clone());
            let acceptance_criteria = active
                .acceptance
                .and_then(|i| cells.get(i))
                .map(|c| split_criteria(c))
                .unwrap_or_default();
            let depends_on = active
                .depends
                .and_then(|i| cells.get(i))
                .map(|c| split_references(c))
                .unwrap_or_default();
            spec.tasks.push(SpecTask {
                local_id,
                title: title.chars().take(160).collect(),
                description: (!description.is_empty()).then(|| description.join("\n")),
                priority,
                completed,
                acceptance_criteria,
                depends_on,
                milestone: current_milestone.clone(),
                labels: Vec::new(),
                source_ref: format!("{source}:{line_no}"),
                identity: normalized_hash(&format!(
                    "{source}\n{heading_path}\ntable\n{identity_key}"
                )),
            });
            last_task = None;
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
    if let Some(finished) = table.take() {
        finished.finish(&mut spec);
    }
    let used: HashSet<String> = spec
        .tasks
        .iter()
        .filter_map(|t| t.milestone.clone())
        .collect();
    spec.milestones
        .retain(|milestone| used.contains(&milestone.local_id));
    if spec.tasks.is_empty() && spec.requirements.is_empty() && spec.features.is_empty() {
        spec.warnings.push(format!("{source}: {UNSTRUCTURED}"));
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
    let suffix = format!(": {UNSTRUCTURED}");
    let (unstructured, other): (Vec<String>, Vec<String>) = merged
        .warnings
        .into_iter()
        .partition(|warning| warning.ends_with(&suffix));
    merged.warnings = other;
    if unstructured.len() > 3 {
        let names: Vec<&str> = unstructured
            .iter()
            .take(3)
            .map(|warning| warning.trim_end_matches(&suffix))
            .collect();
        merged.warnings.push(format!(
            "{} files had nothing structured to import (for example {}); use --agent <provider> to decompose unstructured text",
            unstructured.len(),
            names.join(", ")
        ));
    } else {
        merged.warnings.extend(unstructured);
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

pub fn bootstrap_prompt(
    store: &Store,
    paths: &agent_runner_config::AppPaths,
    project: &Project,
) -> EngineResult<String> {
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
    let config = agent_runner_config::ProjectConfig::load_for(
        paths,
        &project.slug,
        Path::new(&project.root_path),
    )
    .map(|loaded| loaded.config)
    .unwrap_or_default();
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

    #[test]
    fn task_tables_with_separate_id_and_title_columns_keep_titles_and_priorities() {
        let text = "| Task ID | Title | Priority | Depends on |\n|---|---|---|---|\n| T-1 | Add login | high | |\n| T-2 | Add logout | P0 | T-1 |\n| T-3 | Polish copy | low | T-2 |\n";
        let spec = parse_markdown("plan.md", text);
        let titles: Vec<&str> = spec.tasks.iter().map(|t| t.title.as_str()).collect();
        assert_eq!(
            titles,
            vec!["T-1: Add login", "T-2: Add logout", "T-3: Polish copy"]
        );
        let priorities: Vec<Priority> = spec.tasks.iter().map(|t| t.priority).collect();
        assert_eq!(
            priorities,
            vec![Priority::High, Priority::Critical, Priority::Low]
        );
        assert_eq!(
            spec.tasks[2].depends_on,
            vec![spec.tasks[1].local_id.clone()]
        );
    }

    #[test]
    fn imports_task_tables_with_ids_dependencies_and_acceptance() {
        let text = "## Stages\n\n| Stage | Estimate | Work packages |\n|---|---:|---|\n| 0. Baseline | 2-4 | B0, B1 |\n\n## Issue-ready near-term backlog\n\n| ID | Task, subtasks and scope | Depends on | Acceptance | Effort |\n|---|---|---|---|---:|\n| B0 | Pin configure inputs and archive `CTest` outcomes | checkout | Rebuild from empty caches. Attach toolchain hashes | 3-6 days |\n| B1 | Parse candidate scene, validate IDs | B0 | Malformed object leaves state identical | 6-15 days |\n| G3 | One bootstrap for [Play](docs/play.md) and standalone | G1, B1 | Edit world remains unchanged | 15-30 days |\n\n| Risk | Severity |\n|---|---|\n| Scene corruption | Critical |\n";
        let spec = parse_markdown("roadmap.md", text);
        let titles: Vec<&str> = spec.tasks.iter().map(|t| t.title.as_str()).collect();
        assert_eq!(
            titles,
            vec![
                "B0: Pin configure inputs and archive CTest outcomes",
                "B1: Parse candidate scene, validate IDs",
                "G3: One bootstrap for Play and standalone",
            ]
        );
        assert!(
            spec.tasks[0].depends_on.is_empty(),
            "checkout is not a task"
        );
        assert_eq!(
            spec.tasks[0].acceptance_criteria,
            vec!["Rebuild from empty caches", "Attach toolchain hashes"]
        );
        assert_eq!(
            spec.tasks[1].depends_on,
            vec![spec.tasks[0].local_id.clone()]
        );
        assert_eq!(
            spec.tasks[2].depends_on,
            vec!["G1".to_string(), spec.tasks[1].local_id.clone()]
        );
        assert!(
            spec.tasks[0]
                .description
                .as_deref()
                .is_some_and(|d| d.contains("Effort: 3-6 days"))
        );
        assert!(spec.requirements.is_empty() && spec.features.is_empty());
    }

    #[test]
    fn directory_imports_summarize_unstructured_files() {
        let mut specs: Vec<ParsedSpec> = (0..5)
            .map(|i| parse_markdown(&format!("notes{i}.md"), "Just prose."))
            .collect();
        specs.push(parse_markdown("plan.md", "- [ ] Real task"));
        let merged = merge(specs);
        assert_eq!(merged.tasks.len(), 1);
        assert_eq!(merged.warnings.len(), 1, "{:?}", merged.warnings);
        assert!(merged.warnings[0].starts_with("5 files had nothing structured"));
        let single = merge(vec![parse_markdown("one.md", "Prose.")]);
        assert_eq!(single.warnings, vec![format!("one.md: {UNSTRUCTURED}")]);
    }

    fn pdf_with_text(text: &str) -> Vec<u8> {
        let stream = format!("BT /F1 12 Tf 72 720 Td ({text}) Tj ET");
        let objects = [
            "<< /Type /Catalog /Pages 2 0 R >>".to_string(),
            "<< /Type /Pages /Kids [3 0 R] /Count 1 >>".to_string(),
            "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Contents 4 0 R /Resources << /Font << /F1 5 0 R >> >> >>".to_string(),
            format!("<< /Length {} >>\nstream\n{stream}\nendstream", stream.len()),
            "<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>".to_string(),
        ];
        let mut out = b"%PDF-1.4\n".to_vec();
        let mut offsets = Vec::new();
        for (index, object) in objects.iter().enumerate() {
            offsets.push(out.len());
            out.extend(format!("{} 0 obj\n{object}\nendobj\n", index + 1).as_bytes());
        }
        let xref = out.len();
        out.extend(format!("xref\n0 {}\n0000000000 65535 f \n", objects.len() + 1).as_bytes());
        for offset in offsets {
            out.extend(format!("{offset:010} 00000 n \n").as_bytes());
        }
        out.extend(
            format!(
                "trailer\n<< /Size {} /Root 1 0 R >>\nstartxref\n{xref}\n%%EOF\n",
                objects.len() + 1
            )
            .as_bytes(),
        );
        out
    }

    #[test]
    fn reads_text_from_pdfs_and_reports_unreadable_ones() {
        let dir = tempfile::tempdir().expect("tempdir");
        let spec = dir.path().join("spec.pdf");
        std::fs::write(
            &spec,
            pdf_with_text("Build the checkout flow with saved cards"),
        )
        .expect("write");
        let text = read_pdf_text(&spec).expect("text");
        assert!(text.contains("checkout flow"), "{text:?}");

        let blank = dir.path().join("scan.pdf");
        std::fs::write(&blank, pdf_with_text("")).expect("write");
        let error = read_pdf_text(&blank).expect_err("no text").to_string();
        assert!(error.contains("no extractable text"), "{error}");

        let broken = dir.path().join("broken.pdf");
        std::fs::write(&broken, b"%PDF-1.4 not really").expect("write");
        assert!(read_pdf_text(&broken).is_err());

        let loaded = load_sources(dir.path(), dir.path()).expect("directory");
        assert_eq!(loaded.sources.len(), 1);
        assert_eq!(loaded.sources[0].0, "spec.pdf");
        assert_eq!(loaded.warnings.len(), 2, "{:?}", loaded.warnings);
        assert!(load_sources(&broken, dir.path()).is_err());
    }

    #[test]
    fn headings_without_tasks_do_not_become_milestones() {
        let text = "## Milestones and promotion gates\n\nProse only.\n\n## Phase 1: Setup\n\n- [ ] Install tools\n\n## Release criteria\n\nMore prose.\n";
        let spec = parse_markdown("plan.md", text);
        let titles: Vec<&str> = spec.milestones.iter().map(|m| m.title.as_str()).collect();
        assert_eq!(titles, vec!["Phase 1: Setup"]);
        assert_eq!(
            spec.tasks[0].milestone.as_deref(),
            Some(spec.milestones[0].local_id.as_str())
        );
    }
}
