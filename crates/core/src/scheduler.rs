use std::collections::HashMap;

use chrono::{DateTime, Utc};
use serde::Serialize;

use crate::graph::TaskGraph;
use crate::task::{Task, TaskStatus};

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum Readiness {
    Ready,
    WaitingOnDependencies { tasks: Vec<i64> },
    BlockedByDependency { tasks: Vec<i64> },
    CoolingDown { until: DateTime<Utc> },
    Leased,
    NotSchedulable { status: TaskStatus },
}

impl Readiness {
    pub fn label(&self) -> &'static str {
        match self {
            Readiness::Ready => "ready",
            Readiness::WaitingOnDependencies { .. } => "waiting_on_dependencies",
            Readiness::BlockedByDependency { .. } => "blocked_by_dependency",
            Readiness::CoolingDown { .. } => "cooling_down",
            Readiness::Leased => "leased",
            Readiness::NotSchedulable { .. } => "not_schedulable",
        }
    }
}

pub struct Scheduler<'a> {
    tasks: HashMap<i64, &'a Task>,
    graph: &'a TaskGraph,
    depth: HashMap<i64, usize>,
}

impl<'a> Scheduler<'a> {
    pub fn new(tasks: &'a [Task], graph: &'a TaskGraph) -> Self {
        let depth = graph.downstream_depth().unwrap_or_default();
        Scheduler {
            tasks: tasks.iter().map(|task| (task.id, task)).collect(),
            graph,
            depth,
        }
    }

    pub fn readiness(&self, task: &Task, now: DateTime<Utc>) -> Readiness {
        if !task.status.is_schedulable() {
            return Readiness::NotSchedulable {
                status: task.status,
            };
        }
        if task.lease_is_live(now) {
            return Readiness::Leased;
        }
        let mut waiting = Vec::new();
        let mut blocked = Vec::new();
        for dependency in self.graph.dependencies_of(task.id) {
            match self.tasks.get(&dependency).map(|dep| dep.status) {
                Some(TaskStatus::Completed) => {}
                Some(TaskStatus::Failed | TaskStatus::Cancelled | TaskStatus::Blocked) | None => {
                    blocked.push(dependency)
                }
                Some(_) => waiting.push(dependency),
            }
        }
        if !blocked.is_empty() {
            return Readiness::BlockedByDependency { tasks: blocked };
        }
        if !waiting.is_empty() {
            return Readiness::WaitingOnDependencies { tasks: waiting };
        }
        if let Some(until) = task.not_before.filter(|until| *until > now) {
            return Readiness::CoolingDown { until };
        }
        Readiness::Ready
    }

    pub fn ready_tasks(&self, now: DateTime<Utc>) -> Vec<&'a Task> {
        let mut ready: Vec<&Task> = self
            .tasks
            .values()
            .copied()
            .filter(|task| self.readiness(task, now) == Readiness::Ready)
            .collect();
        ready.sort_by_key(|task| self.rank(task));
        ready
    }

    pub fn next(&self, now: DateTime<Utc>) -> Option<&'a Task> {
        self.ready_tasks(now).into_iter().next()
    }

    pub fn next_wake_time(&self, now: DateTime<Utc>) -> Option<DateTime<Utc>> {
        self.tasks
            .values()
            .filter_map(|task| match self.readiness(task, now) {
                Readiness::CoolingDown { until } => Some(until),
                _ => None,
            })
            .min()
    }

    fn rank(&self, task: &Task) -> (u8, std::cmp::Reverse<usize>, i64, i64) {
        (
            task.priority.rank(),
            std::cmp::Reverse(self.depth.get(&task.id).copied().unwrap_or(0)),
            task.position,
            task.id,
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::task::{Priority, TaskKind};
    use chrono::Duration;

    fn task(id: i64, priority: Priority, status: TaskStatus) -> Task {
        let now = Utc::now();
        Task {
            id,
            project_id: 1,
            key: format!("T-{id}"),
            title: format!("Task {id}"),
            description: None,
            kind: TaskKind::Task,
            priority,
            status,
            feature_id: None,
            milestone_id: None,
            parent_id: None,
            labels: vec![],
            acceptance_criteria: vec![],
            source_refs: vec![],
            attempts: 0,
            max_attempts: 3,
            continuations: 0,
            not_before: None,
            blocked_reason: None,
            blocker_kind: None,
            lease_owner: None,
            lease_expires_at: None,
            completion_source: None,
            position: id,
            created_at: now,
            updated_at: now,
            completed_at: None,
        }
    }

    #[test]
    fn picks_highest_priority_ready_task() {
        let tasks = vec![
            task(1, Priority::Low, TaskStatus::Pending),
            task(2, Priority::High, TaskStatus::Pending),
            task(3, Priority::Critical, TaskStatus::Pending),
        ];
        let graph = TaskGraph::new([1, 2, 3], [(3, 1)]);
        let scheduler = Scheduler::new(&tasks, &graph);
        assert_eq!(scheduler.next(Utc::now()).map(|t| t.id), Some(2));
    }

    #[test]
    fn prefers_tasks_that_unblock_more_work() {
        let tasks = vec![
            task(1, Priority::Medium, TaskStatus::Pending),
            task(2, Priority::Medium, TaskStatus::Pending),
            task(3, Priority::Medium, TaskStatus::Pending),
        ];
        let graph = TaskGraph::new([1, 2, 3], [(3, 2)]);
        let scheduler = Scheduler::new(&tasks, &graph);
        assert_eq!(scheduler.next(Utc::now()).map(|t| t.id), Some(2));
    }

    #[test]
    fn failed_dependency_blocks_without_stalling_others() {
        let tasks = vec![
            task(1, Priority::High, TaskStatus::Failed),
            task(2, Priority::High, TaskStatus::Pending),
            task(3, Priority::Low, TaskStatus::Pending),
        ];
        let graph = TaskGraph::new([1, 2, 3], [(2, 1)]);
        let scheduler = Scheduler::new(&tasks, &graph);
        assert!(matches!(
            scheduler.readiness(&tasks[1], Utc::now()),
            Readiness::BlockedByDependency { .. }
        ));
        assert_eq!(scheduler.next(Utc::now()).map(|t| t.id), Some(3));
    }

    #[test]
    fn respects_retry_backoff_and_leases() {
        let now = Utc::now();
        let mut cooling = task(1, Priority::Critical, TaskStatus::Retrying);
        cooling.not_before = Some(now + Duration::minutes(5));
        let mut leased = task(2, Priority::Critical, TaskStatus::Pending);
        leased.lease_owner = Some("run-a".into());
        leased.lease_expires_at = Some(now + Duration::minutes(1));
        let free = task(3, Priority::Low, TaskStatus::Pending);
        let tasks = vec![cooling, leased, free];
        let graph = TaskGraph::new([1, 2, 3], []);
        let scheduler = Scheduler::new(&tasks, &graph);
        assert_eq!(scheduler.next(now).map(|t| t.id), Some(3));
        assert_eq!(
            scheduler.next_wake_time(now),
            Some(now + Duration::minutes(5))
        );
    }
}
