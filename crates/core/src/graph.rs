use std::collections::{BTreeMap, BTreeSet, HashMap};

use crate::error::DomainError;

#[derive(Debug, Clone, Default)]
pub struct TaskGraph {
    dependencies: BTreeMap<i64, BTreeSet<i64>>,
    dependents: BTreeMap<i64, BTreeSet<i64>>,
}

impl TaskGraph {
    pub fn new(
        nodes: impl IntoIterator<Item = i64>,
        edges: impl IntoIterator<Item = (i64, i64)>,
    ) -> Self {
        let mut graph = TaskGraph::default();
        for node in nodes {
            graph.add_node(node);
        }
        for (task, depends_on) in edges {
            graph.add_node(task);
            graph.add_node(depends_on);
            graph
                .dependencies
                .entry(task)
                .or_default()
                .insert(depends_on);
            graph.dependents.entry(depends_on).or_default().insert(task);
        }
        graph
    }

    fn add_node(&mut self, node: i64) {
        self.dependencies.entry(node).or_default();
        self.dependents.entry(node).or_default();
    }

    pub fn nodes(&self) -> impl Iterator<Item = i64> + '_ {
        self.dependencies.keys().copied()
    }

    pub fn dependencies_of(&self, task: i64) -> impl Iterator<Item = i64> + '_ {
        self.dependencies.get(&task).into_iter().flatten().copied()
    }

    pub fn dependents_of(&self, task: i64) -> impl Iterator<Item = i64> + '_ {
        self.dependents.get(&task).into_iter().flatten().copied()
    }

    pub fn would_create_cycle(&self, task: i64, depends_on: i64) -> Option<Vec<i64>> {
        if task == depends_on {
            return Some(vec![task, task]);
        }
        let mut stack = vec![(depends_on, vec![depends_on])];
        let mut seen = BTreeSet::new();
        while let Some((node, path)) = stack.pop() {
            if node == task {
                let mut cycle = vec![task];
                cycle.extend(path);
                return Some(cycle);
            }
            if !seen.insert(node) {
                continue;
            }
            for next in self.dependencies_of(node) {
                let mut next_path = path.clone();
                next_path.push(next);
                stack.push((next, next_path));
            }
        }
        None
    }

    pub fn validate_edge(&self, task: i64, depends_on: i64) -> Result<(), DomainError> {
        if task == depends_on {
            return Err(DomainError::SelfDependency(task.to_string()));
        }
        match self.would_create_cycle(task, depends_on) {
            Some(path) => Err(DomainError::DependencyCycle {
                path: path.iter().map(i64::to_string).collect(),
            }),
            None => Ok(()),
        }
    }

    pub fn find_cycle(&self) -> Option<Vec<i64>> {
        #[derive(Clone, Copy, PartialEq)]
        enum Mark {
            Visiting,
            Done,
        }
        let mut marks: HashMap<i64, Mark> = HashMap::new();
        for start in self.nodes() {
            if marks.contains_key(&start) {
                continue;
            }
            let mut path: Vec<i64> = Vec::new();
            let mut stack: Vec<(i64, Vec<i64>)> =
                vec![(start, self.dependencies_of(start).collect())];
            marks.insert(start, Mark::Visiting);
            path.push(start);
            while let Some((node, pending)) = stack.last_mut() {
                let node = *node;
                match pending.pop() {
                    Some(next) => match marks.get(&next) {
                        Some(Mark::Visiting) => {
                            let begin = path.iter().position(|&n| n == next).unwrap_or(0);
                            let mut cycle = path[begin..].to_vec();
                            cycle.push(next);
                            return Some(cycle);
                        }
                        Some(Mark::Done) => {}
                        None => {
                            marks.insert(next, Mark::Visiting);
                            path.push(next);
                            stack.push((next, self.dependencies_of(next).collect()));
                        }
                    },
                    None => {
                        marks.insert(node, Mark::Done);
                        path.pop();
                        stack.pop();
                    }
                }
            }
        }
        None
    }

    pub fn topological_order(&self) -> Result<Vec<i64>, DomainError> {
        let mut remaining: BTreeMap<i64, usize> = self
            .dependencies
            .iter()
            .map(|(node, deps)| (*node, deps.len()))
            .collect();
        let mut ready: BTreeSet<i64> = remaining
            .iter()
            .filter(|(_, count)| **count == 0)
            .map(|(node, _)| *node)
            .collect();
        let mut order = Vec::with_capacity(remaining.len());
        while let Some(node) = ready.pop_first() {
            order.push(node);
            remaining.remove(&node);
            for dependent in self.dependents_of(node) {
                if let Some(count) = remaining.get_mut(&dependent) {
                    *count -= 1;
                    if *count == 0 {
                        ready.insert(dependent);
                    }
                }
            }
        }
        if remaining.is_empty() {
            Ok(order)
        } else {
            let path = self
                .find_cycle()
                .unwrap_or_else(|| remaining.keys().copied().collect());
            Err(DomainError::DependencyCycle {
                path: path.iter().map(i64::to_string).collect(),
            })
        }
    }

    pub fn downstream_depth(&self) -> Result<HashMap<i64, usize>, DomainError> {
        let order = self.topological_order()?;
        let mut depth: HashMap<i64, usize> = HashMap::with_capacity(order.len());
        for node in order.iter().rev() {
            let longest = self
                .dependents_of(*node)
                .map(|dependent| depth.get(&dependent).copied().unwrap_or(0) + 1)
                .max()
                .unwrap_or(0);
            depth.insert(*node, longest);
        }
        Ok(depth)
    }

    pub fn critical_path(&self) -> Result<Vec<i64>, DomainError> {
        let depth = self.downstream_depth()?;
        let start = self
            .nodes()
            .filter(|node| self.dependencies_of(*node).next().is_none())
            .max_by_key(|node| {
                (
                    depth.get(node).copied().unwrap_or(0),
                    std::cmp::Reverse(*node),
                )
            });
        let mut path = Vec::new();
        let mut current = start;
        while let Some(node) = current {
            path.push(node);
            current = self.dependents_of(node).max_by_key(|next| {
                (
                    depth.get(next).copied().unwrap_or(0),
                    std::cmp::Reverse(*next),
                )
            });
        }
        Ok(path)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn chain() -> TaskGraph {
        TaskGraph::new([1, 2, 3, 4], [(2, 1), (3, 2), (4, 1)])
    }

    #[test]
    fn orders_dependencies_first() {
        let order = chain().topological_order().expect("acyclic");
        let position = |n| order.iter().position(|&x| x == n).expect("present");
        assert!(position(1) < position(2));
        assert!(position(2) < position(3));
        assert!(position(1) < position(4));
    }

    #[test]
    fn detects_cycles() {
        let graph = TaskGraph::new([1, 2, 3], [(1, 2), (2, 3), (3, 1)]);
        let cycle = graph.find_cycle().expect("cycle");
        assert_eq!(cycle.first(), cycle.last());
        assert!(graph.topological_order().is_err());
    }

    #[test]
    fn rejects_edges_that_close_a_cycle() {
        let graph = chain();
        assert!(graph.validate_edge(1, 3).is_err());
        assert!(graph.validate_edge(1, 1).is_err());
        assert!(graph.validate_edge(4, 3).is_ok());
    }

    #[test]
    fn computes_critical_path() {
        let graph = chain();
        assert_eq!(graph.critical_path().expect("acyclic"), vec![1, 2, 3]);
        let depth = graph.downstream_depth().expect("acyclic");
        assert_eq!(depth[&1], 2);
        assert_eq!(depth[&3], 0);
    }

    #[test]
    fn handles_large_graphs_without_recursion() {
        let n = 20_000;
        let graph = TaskGraph::new(0..n, (1..n).map(|i| (i, i - 1)));
        assert!(graph.find_cycle().is_none());
        assert_eq!(
            graph.topological_order().expect("acyclic").len(),
            n as usize
        );
    }
}
