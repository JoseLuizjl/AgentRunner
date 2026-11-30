use std::collections::HashMap;

use agent_runner_core::{
    Feature, Milestone, Project, Readiness, RunScope, Scheduler, Session, Task, TaskGraph,
    TaskStatus, Verification,
};
use agent_runner_store::{NewTask, Store, TaskFilter, TaskHistoryEntry};
use chrono::{DateTime, Utc};
use serde::Serialize;

use crate::{EngineError, EngineResult};

#[derive(Debug, Clone, Default)]
pub struct TaskInput {
    pub task: Option<NewTask>,
    pub depends_on: Vec<String>,
    pub feature_key: Option<String>,
    pub milestone_key: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct TaskRef {
    pub key: String,
    pub title: String,
    pub status: TaskStatus,
}

impl From<&Task> for TaskRef {
    fn from(task: &Task) -> Self {
        TaskRef {
            key: task.key.clone(),
            title: task.title.clone(),
            status: task.status,
        }
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct TaskView {
    pub task: Task,
    pub readiness: Readiness,
    pub dependencies: Vec<TaskRef>,
    pub dependents: Vec<TaskRef>,
    pub feature: Option<Feature>,
    pub milestone: Option<Milestone>,
    pub history: Vec<TaskHistoryEntry>,
    pub verifications: Vec<Verification>,
    pub sessions: Vec<Session>,
}

#[derive(Debug, Clone, Serialize)]
pub struct NextTask {
    pub task: Option<Task>,
    pub reason: String,
    pub ready_count: usize,
    pub waiting_count: usize,
    pub blocked_count: usize,
    pub failed_count: usize,
    pub next_wake: Option<DateTime<Utc>>,
}

#[derive(Debug, Clone, Serialize)]
pub struct GraphView {
    pub order: Vec<TaskRef>,
    pub critical_path: Vec<String>,
    pub edges: Vec<(String, String)>,
}

pub struct ProjectSnapshot {
    pub tasks: Vec<Task>,
    pub graph: TaskGraph,
}

impl ProjectSnapshot {
    pub fn load(store: &Store, project_id: i64) -> EngineResult<ProjectSnapshot> {
        Ok(ProjectSnapshot {
            tasks: store.list_tasks(project_id, &TaskFilter::default())?,
            graph: store.task_graph(project_id)?,
        })
    }

    pub fn scheduler(&self) -> Scheduler<'_> {
        Scheduler::new(&self.tasks, &self.graph)
    }

    pub fn by_id(&self) -> HashMap<i64, &Task> {
        self.tasks.iter().map(|task| (task.id, task)).collect()
    }
}

pub fn resolve_task(store: &Store, project: &Project, key: &str) -> EngineResult<Task> {
    Ok(store.task_by_key(project.id, key)?)
}

pub fn create_task(store: &mut Store, project: &Project, input: TaskInput) -> EngineResult<Task> {
    let mut task = input
        .task
        .ok_or_else(|| EngineError::Invalid("task details are required".into()))?;
    let dependencies = input
        .depends_on
        .iter()
        .map(|key| resolve_task(store, project, key))
        .collect::<EngineResult<Vec<_>>>()?;
    if let Some(key) = &input.feature_key {
        task.feature_id = Some(store.feature_by_key(project.id, key)?.id);
    }
    if let Some(key) = &input.milestone_key {
        task.milestone_id = Some(store.milestone_by_key(project.id, key)?.id);
    }
    let created = store.create_task(project.id, &task)?;
    for dependency in dependencies {
        store.add_dependency(created.id, dependency.id)?;
    }
    Ok(store.task(created.id)?)
}

pub fn task_view(store: &Store, project: &Project, key: &str) -> EngineResult<TaskView> {
    let task = resolve_task(store, project, key)?;
    let snapshot = ProjectSnapshot::load(store, project.id)?;
    let by_id = snapshot.by_id();
    let refs = |ids: Vec<i64>| -> Vec<TaskRef> {
        ids.into_iter()
            .filter_map(|id| by_id.get(&id).map(|task| TaskRef::from(*task)))
            .collect()
    };
    let readiness = snapshot.scheduler().readiness(&task, Utc::now());
    let dependencies = refs(snapshot.graph.dependencies_of(task.id).collect());
    let dependents = refs(snapshot.graph.dependents_of(task.id).collect());
    let feature = task.feature_id.map(|id| store.feature(id)).transpose()?;
    let milestone = match task.milestone_id {
        Some(id) => store
            .list_milestones(project.id)?
            .into_iter()
            .find(|milestone| milestone.id == id),
        None => None,
    };
    Ok(TaskView {
        readiness,
        dependencies,
        dependents,
        feature,
        milestone,
        history: store.task_history(task.id)?,
        verifications: store.verifications(project.id, Some(task.id), 20)?,
        sessions: store.sessions_for_task(task.id)?,
        task,
    })
}

pub fn in_scope(task: &Task, scope: &RunScope, milestone_id: Option<i64>) -> bool {
    if scope.is_unrestricted() {
        return true;
    }
    let key_match = scope.task_keys.is_empty()
        || scope
            .task_keys
            .iter()
            .any(|key| key.eq_ignore_ascii_case(&task.key));
    let label_match = scope.labels.is_empty()
        || scope.labels.iter().any(|label| {
            task.labels
                .iter()
                .any(|own| own.eq_ignore_ascii_case(label))
        });
    let milestone_match = scope.milestone_key.is_none()
        || (milestone_id.is_some() && task.milestone_id == milestone_id);
    key_match && label_match && milestone_match
}

pub fn scope_milestone(
    store: &Store,
    project: &Project,
    scope: &RunScope,
) -> EngineResult<Option<i64>> {
    scope
        .milestone_key
        .as_ref()
        .map(|key| {
            store
                .milestone_by_key(project.id, key)
                .map(|milestone| milestone.id)
        })
        .transpose()
        .map_err(Into::into)
}

pub fn next_task(store: &Store, project: &Project, scope: &RunScope) -> EngineResult<NextTask> {
    let snapshot = ProjectSnapshot::load(store, project.id)?;
    let milestone = scope_milestone(store, project, scope)?;
    let scheduler = snapshot.scheduler();
    let now = Utc::now();
    let mut ready_count = 0;
    let mut waiting_count = 0;
    let mut blocked_count = 0;
    let mut failed_count = 0;
    for task in snapshot
        .tasks
        .iter()
        .filter(|task| in_scope(task, scope, milestone))
    {
        match scheduler.readiness(task, now) {
            Readiness::Ready => ready_count += 1,
            Readiness::WaitingOnDependencies { .. }
            | Readiness::CoolingDown { .. }
            | Readiness::Leased => waiting_count += 1,
            Readiness::BlockedByDependency { .. } => blocked_count += 1,
            Readiness::NotSchedulable {
                status: TaskStatus::Blocked,
            } => blocked_count += 1,
            Readiness::NotSchedulable {
                status: TaskStatus::Failed,
            } => failed_count += 1,
            Readiness::NotSchedulable { .. } => {}
        }
    }
    let task = scheduler
        .ready_tasks(now)
        .into_iter()
        .find(|task| in_scope(task, scope, milestone))
        .cloned();
    let reason = match &task {
        Some(task) => format!(
            "highest-ranked ready task (priority {}, unblocks dependents first, then backlog order)",
            task.priority
        ),
        None if waiting_count > 0 => {
            "no task is ready; remaining work waits on dependencies, retries or leases".to_string()
        }
        None if blocked_count > 0 => "no task is ready; remaining work is blocked".to_string(),
        None if failed_count > 0 => {
            "no task is ready; remaining tasks failed and need attention".to_string()
        }
        None => "no open tasks in scope".to_string(),
    };
    Ok(NextTask {
        next_wake: scheduler.next_wake_time(now),
        task,
        reason,
        ready_count,
        waiting_count,
        blocked_count,
        failed_count,
    })
}

pub fn graph_view(store: &Store, project: &Project) -> EngineResult<GraphView> {
    let snapshot = ProjectSnapshot::load(store, project.id)?;
    let by_id = snapshot.by_id();
    let key = |id: i64| {
        by_id
            .get(&id)
            .map(|task| task.key.clone())
            .unwrap_or_else(|| id.to_string())
    };
    let order = snapshot
        .graph
        .topological_order()?
        .into_iter()
        .filter_map(|id| by_id.get(&id).map(|task| TaskRef::from(*task)))
        .collect();
    let critical_path = snapshot
        .graph
        .critical_path()?
        .into_iter()
        .map(key)
        .collect();
    let edges = store
        .dependencies(project.id)?
        .into_iter()
        .map(|(task, depends_on)| (key(task), key(depends_on)))
        .collect();
    Ok(GraphView {
        order,
        critical_path,
        edges,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use agent_runner_core::Priority;
    use agent_runner_store::NewProject;

    fn setup() -> (Store, Project) {
        let mut store = Store::open_in_memory().expect("store");
        let project = store
            .insert_project(&NewProject {
                name: "Org".into(),
                root_path: "/org".into(),
                ..NewProject::default()
            })
            .expect("project");
        (store, project)
    }

    fn add(
        store: &mut Store,
        project: &Project,
        title: &str,
        priority: Priority,
        depends_on: &[&str],
    ) -> Task {
        let mut task = NewTask::titled(title);
        task.priority = priority;
        create_task(
            store,
            project,
            TaskInput {
                task: Some(task),
                depends_on: depends_on.iter().map(|s| s.to_string()).collect(),
                ..TaskInput::default()
            },
        )
        .expect("task")
    }

    #[test]
    fn next_task_follows_dependencies_then_priority() {
        let (mut store, project) = setup();
        let schema = add(&mut store, &project, "Schema", Priority::Medium, &[]);
        add(
            &mut store,
            &project,
            "API",
            Priority::Critical,
            &[&schema.key],
        );
        add(&mut store, &project, "Docs", Priority::Low, &[]);
        let next = next_task(&store, &project, &RunScope::default()).expect("next");
        assert_eq!(next.task.map(|t| t.title), Some("Schema".to_string()));
        assert_eq!(next.waiting_count, 1);
        let graph = graph_view(&store, &project).expect("graph");
        assert_eq!(
            graph.critical_path.first().map(String::as_str),
            Some(schema.key.as_str())
        );
    }

    #[test]
    fn scope_restricts_selection() {
        let (mut store, project) = setup();
        add(&mut store, &project, "A", Priority::High, &[]);
        let b = add(&mut store, &project, "B", Priority::Low, &[]);
        let scope = RunScope {
            task_keys: vec![b.key.clone()],
            ..RunScope::default()
        };
        let next = next_task(&store, &project, &scope).expect("next");
        assert_eq!(next.task.map(|t| t.key), Some(b.key));
    }

    #[test]
    fn unknown_dependency_is_rejected_before_creating_the_task() {
        let (mut store, project) = setup();
        let result = create_task(
            &mut store,
            &project,
            TaskInput {
                task: Some(NewTask::titled("Orphan")),
                depends_on: vec!["ORG-99".into()],
                ..TaskInput::default()
            },
        );
        assert!(result.is_err());
        assert!(
            store
                .list_tasks(project.id, &TaskFilter::default())
                .expect("tasks")
                .is_empty()
        );
    }
}
