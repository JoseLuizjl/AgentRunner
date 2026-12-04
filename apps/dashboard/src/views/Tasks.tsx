import { useState } from "react";
import type { ReactNode } from "react";

import type { TaskRow } from "../api";
import { NewTaskButton, TaskControls } from "../actions";
import { CliCommand, Failure, Loading, PageHead, Section, Tabs } from "../components";
import { duration, plural, priorityLabel, relative, titleCase } from "../format";
import { href, useApi } from "../hooks";
import { Icons, ProviderBadge, StatusIcon } from "../icons";

type Group = "blocked" | "progress" | "todo" | "done";
export type SortOrder = "priority" | "updated" | "key";

const LANE_LIMIT = 40;
const PRIORITY_RANK: Record<string, number> = { critical: 0, high: 1, medium: 2, low: 3 };

function keyNumber(key: string): number {
  const match = /(\d+)$/.exec(key);
  return match ? Number(match[1]) : Number.MAX_SAFE_INTEGER;
}

export function sortTasks(tasks: TaskRow[], order: SortOrder): TaskRow[] {
  const byKey = (a: TaskRow, b: TaskRow) => keyNumber(a.key) - keyNumber(b.key) || a.key.localeCompare(b.key);
  const compare: Record<SortOrder, (a: TaskRow, b: TaskRow) => number> = {
    priority: (a, b) => (PRIORITY_RANK[a.priority] ?? 9) - (PRIORITY_RANK[b.priority] ?? 9) || byKey(a, b),
    updated: (a, b) => b.updated_at.localeCompare(a.updated_at) || byKey(a, b),
    key: byKey,
  };
  return [...tasks].sort(compare[order]);
}

export function groupOf(task: TaskRow): Group {
  if (task.status === "blocked" || task.status === "failed" || task.readiness === "blocked_by_dependency") return "blocked";
  if (["running", "verifying", "retrying", "waiting"].includes(task.status)) return "progress";
  if (task.status === "completed" || task.status === "cancelled") return "done";
  return "todo";
}

export function matches(task: TaskRow, filter: string): boolean {
  const terms = filter.toLowerCase().split(/\s+/).filter(Boolean);
  return terms.every((term) => {
    const [field, value] = term.includes(":") ? term.split(":", 2) : [null, term];
    if (!value) return true;
    switch (field) {
      case "status":
        return task.status.includes(value) || task.readiness.includes(value);
      case "label":
        return task.labels.some((label) => label.toLowerCase().includes(value));
      case "priority":
        return task.priority.startsWith(value);
      case "agent":
        return (task.session?.provider ?? "").includes(value);
      case "milestone":
      case "phase":
        return `${task.milestone?.key ?? ""} ${task.milestone?.title ?? ""}`.toLowerCase().includes(value);
      default:
        return `${task.key} ${task.title} ${task.labels.join(" ")}`.toLowerCase().includes(value);
    }
  });
}

function meta(task: TaskRow): string {
  if (task.status === "blocked") return task.blocks > 0 ? `Blocks ${task.blocks}` : task.blocked_reason ?? "Blocked";
  if (task.status === "failed") return `Failed after ${plural(task.attempts, "attempt")}`;
  if (task.readiness === "blocked_by_dependency") return `After ${task.depends_on.join(", ")}`;
  if (task.session) return duration(task.session.started_at);
  if (task.status === "retrying") return `Attempt ${task.attempts + 1}`;
  if (task.readiness === "waiting_on_dependencies") return `After ${task.depends_on.join(", ")}`;
  if (task.status === "completed") return task.completion_source === "verified" ? "Verified" : titleCase(task.completion_source ?? "done");
  return priorityLabel(task.priority);
}

/** Board cards show priority separately, so the detail line explains the state instead. */
export function cardDetail(task: TaskRow): string {
  if (task.status === "blocked") return task.blocked_reason ?? "Blocked";
  if (task.status === "pending" && task.readiness === "ready") return "Ready";
  return meta(task);
}

function TaskLine({ slug, task }: { slug: string; task: TaskRow }) {
  const state = groupOf(task) === "blocked" ? "blocked" : groupOf(task) === "progress" ? "running" : task.status;
  return (
    <li>
      <a className="row clickable" href={href({ view: "project", slug, tab: "tasks", item: task.key })}>
        <StatusIcon state={state} />
        <span className="key">{task.key}</span>
        <span className="main title">{task.title}</span>
        {task.session ? <ProviderBadge provider={task.session.provider} /> : null}
        <span className="meta">{meta(task)}</span>
      </a>
    </li>
  );
}

function TaskCard({ slug, task }: { slug: string; task: TaskRow }) {
  const tags = [task.milestone?.title, ...task.labels].filter(Boolean).join(" · ");
  return (
    <li>
      <a className="card" href={href({ view: "project", slug, tab: "tasks", item: task.key })}>
        <span className="card-top">
          <span className="key">{task.key}</span>
          {task.session ? <ProviderBadge provider={task.session.provider} /> : null}
          <span className={`priority ${task.priority}`}>{priorityLabel(task.priority)}</span>
        </span>
        <span className="card-title" title={task.title}>
          {task.title}
        </span>
        <span className={groupOf(task) === "blocked" ? "card-meta tone-blocked" : "card-meta"} title={cardDetail(task)}>
          {cardDetail(task)}
        </span>
        {tags ? <span className="card-tags">{tags}</span> : null}
      </a>
    </li>
  );
}

const LANES: { group: Group; title: string; empty: string }[] = [
  { group: "todo", title: "To do", empty: "Nothing waiting." },
  { group: "progress", title: "In progress", empty: "No agent is working." },
  { group: "blocked", title: "Blocked", empty: "Nothing blocked." },
  { group: "done", title: "Done", empty: "Nothing finished yet." },
];

function Board({ slug, groups }: { slug: string; groups: Record<Group, TaskRow[]> }) {
  const [open, setOpen] = useState<Partial<Record<Group, boolean>>>({});
  return (
    <div className="board-scroll">
      <div className="board">
        {LANES.map(({ group, title, empty }) => {
          const tasks = groups[group];
          const shown = open[group] ? tasks : tasks.slice(0, LANE_LIMIT);
          return (
            <section className="lane" key={group} aria-label={`${title}, ${plural(tasks.length, "task")}`}>
              <header className="lane-head">
                <h3>{title}</h3>
                <span className="count">{tasks.length}</span>
              </header>
              {tasks.length === 0 ? <p className="lane-empty">{empty}</p> : <ul className="cards">{shown.map((task) => <TaskCard key={task.key} slug={slug} task={task} />)}</ul>}
              {shown.length < tasks.length ? (
                <button type="button" className="disclosure lane-more" onClick={() => setOpen({ ...open, [group]: true })}>
                  Show {tasks.length - shown.length} more
                </button>
              ) : null}
            </section>
          );
        })}
      </div>
    </div>
  );
}

function Toolbar({ children }: { children: ReactNode }) {
  return <div className="toolbar">{children}</div>;
}

export function TasksView({ slug, item }: { slug: string; item?: string }) {
  const { data, error, loading } = useApi<{ tasks: TaskRow[] }>(`/projects/${encodeURIComponent(slug)}/tasks`);
  const [mode, setMode] = useState<"list" | "board">("list");
  const [filter, setFilter] = useState("");
  const [order, setOrder] = useState<SortOrder>("priority");
  const [expanded, setExpanded] = useState(false);
  if (item) return <TaskDetail slug={slug} taskKey={item} />;
  if (error) return <Failure error={error} />;
  if (loading && !data) return <Loading />;
  const tasks = sortTasks((data?.tasks ?? []).filter((task) => matches(task, filter)), order);
  const groups: Record<Group, TaskRow[]> = { blocked: [], progress: [], todo: [], done: [] };
  tasks.forEach((task) => groups[groupOf(task)].push(task));
  groups.done.sort((a, b) => (b.completed_at ?? b.updated_at).localeCompare(a.completed_at ?? a.updated_at));
  const all = data?.tasks ?? [];
  const count = (group: Group) => all.filter((task) => groupOf(task) === group).length;
  const lede = `${count("blocked")} blocked, ${count("progress")} in progress, ${count("todo")} to do.`;
  const visibleTodo = expanded ? groups.todo : groups.todo.slice(0, 8);
  return (
    <div className={mode === "board" ? "page board-page" : "page"}>
      <PageHead title="Tasks" lede={lede} action={<NewTaskButton slug={slug} />} />
      <Tabs value={mode} onChange={setMode} options={[{ value: "list", label: "List" }, { value: "board", label: "Board" }]} />
      <Toolbar>
        <label className="input">
          <Icons.search />
          <input type="search" value={filter} onChange={(event) => setFilter(event.target.value)} placeholder="Search or filter, for example “status:blocked”" aria-label="Filter tasks" />
        </label>
        <label className="select">
          <span>Sort</span>
          <select value={order} onChange={(event) => setOrder(event.target.value as SortOrder)}>
            <option value="priority">Priority</option>
            <option value="updated">Recently updated</option>
            <option value="key">Key</option>
          </select>
        </label>
        {filter && tasks.length !== all.length ? <span className="more">{plural(tasks.length, "match", "matches")}</span> : null}
      </Toolbar>
      {all.length === 0 ? (
        <div className="empty">
          <h2>No tasks yet</h2>
          <p>Add a task or import a checklist, roadmap or specification.</p>
          <CliCommand command={`agent-runner -p ${slug} plan --import <file-or-folder>`} />
        </div>
      ) : mode === "list" ? (
        <>
          {(["blocked", "progress"] as const).map((group) =>
            groups[group].length > 0 ? (
              <Section key={group} title={group === "blocked" ? "Blocked" : "In progress"} count={groups[group].length}>
                <ul className="rows">{groups[group].map((task) => <TaskLine key={task.key} slug={slug} task={task} />)}</ul>
              </Section>
            ) : null,
          )}
          <Section title="To do" count={groups.todo.length}>
            <ul className="rows">{visibleTodo.map((task) => <TaskLine key={task.key} slug={slug} task={task} />)}</ul>
          </Section>
          {expanded && groups.done.length > 0 ? (
            <Section title="Done" count={groups.done.length}>
              <ul className="rows">{groups.done.map((task) => <TaskLine key={task.key} slug={slug} task={task} />)}</ul>
            </Section>
          ) : null}
          {(groups.todo.length > visibleTodo.length || (!expanded && groups.done.length > 0)) ? (
            <button type="button" className="disclosure more" onClick={() => setExpanded(true)}>
              <Icons.chevron /> Show {groups.todo.length - visibleTodo.length} more to do and {groups.done.length} done
            </button>
          ) : null}
        </>
      ) : (
        <Board slug={slug} groups={groups} />
      )}
    </div>
  );
}

interface TaskView {
  task: TaskRow & { description: string | null; acceptance_criteria: string[]; source_refs: string[]; lease_owner: string | null };
  readiness: { state: string };
  dependencies: { key: string; title: string; status: string }[];
  dependents: { key: string; title: string; status: string }[];
  history: { from_status: string | null; to_status: string; reason: string | null; actor: string; created_at: string }[];
  verifications: { id: number; gate: string; command: string; passed: boolean; exit_code: number | null; output_excerpt: string; created_at: string }[];
  sessions: { id: string; provider: string; status: string; started_at: string; summary: string | null }[];
  milestone: { key: string; title: string } | null;
}

function TaskDetail({ slug, taskKey }: { slug: string; taskKey: string }) {
  const { data, error, loading } = useApi<TaskView>(`/projects/${encodeURIComponent(slug)}/tasks/${encodeURIComponent(taskKey)}`);
  if (error) return <Failure error={error} />;
  if (loading && !data) return <Loading />;
  if (!data) return null;
  const { task } = data;
  return (
    <div className="page">
      <a className="back" href={href({ view: "project", slug, tab: "tasks" })}>
        <Icons.back /> Tasks
      </a>
      <PageHead title={task.title} lede={`${task.key} · ${titleCase(data.readiness.state === "not_schedulable" ? task.status : data.readiness.state)} · ${priorityLabel(task.priority)} · attempt ${task.attempts} of ${task.max_attempts}`} />
      <TaskControls key={`${task.key}-${task.updated_at}`} slug={slug} task={{ ...task, milestone: data.milestone?.key ?? "" }} />
      {task.blocked_reason ? <p className="tone-blocked">{task.blocked_reason}</p> : null}
      {task.description ? <p>{task.description}</p> : null}
      {task.acceptance_criteria.length > 0 ? (
        <Section title="Acceptance criteria">
          <ul>{task.acceptance_criteria.map((criterion, index) => <li key={index}>{criterion}</li>)}</ul>
        </Section>
      ) : null}
      {data.dependencies.length + data.dependents.length > 0 ? (
        <Section title="Dependencies">
          <ul className="rows">
            {data.dependencies.map((dep) => (
              <li key={`d${dep.key}`}>
                <a className="row clickable" href={href({ view: "project", slug, tab: "tasks", item: dep.key })}>
                  <StatusIcon state={dep.status} />
                  <span className="key">{dep.key}</span>
                  <span className="main">{dep.title}</span>
                  <span className="meta">Needed first</span>
                </a>
              </li>
            ))}
            {data.dependents.map((dep) => (
              <li key={`r${dep.key}`}>
                <a className="row clickable" href={href({ view: "project", slug, tab: "tasks", item: dep.key })}>
                  <StatusIcon state={dep.status} />
                  <span className="key">{dep.key}</span>
                  <span className="main">{dep.title}</span>
                  <span className="meta">Waits for this</span>
                </a>
              </li>
            ))}
          </ul>
        </Section>
      ) : null}
      <Section title="Verification" count={data.verifications.length}>
        {data.verifications.length === 0 ? (
          <p className="more">No verification has run for this task.</p>
        ) : (
          <ul className="rows">
            {data.verifications.map((verification) => (
              <li key={verification.id} className="row">
                <StatusIcon state={verification.passed ? "completed" : "failed"} />
                <span className="main">
                  <span className="title">{verification.gate}</span>
                  <span className="sub mono">{verification.command}</span>
                  {!verification.passed && verification.output_excerpt ? <pre className="mono sub">{verification.output_excerpt.slice(-1200)}</pre> : null}
                </span>
                <span className="meta">{relative(verification.created_at)}</span>
              </li>
            ))}
          </ul>
        )}
      </Section>
      {data.sessions.length > 0 ? (
        <Section title="Sessions" count={data.sessions.length}>
          <ul className="rows">
            {data.sessions.map((session) => (
              <li key={session.id}>
                <a className="row clickable" href={href({ view: "session", id: session.id })}>
                  <ProviderBadge provider={session.provider} />
                  <span className="main">
                    <span className="title">{session.summary ?? session.id.slice(0, 8)}</span>
                  </span>
                  <span className={`status ${session.status}`}>{titleCase(session.status)}</span>
                  <span className="meta">{relative(session.started_at)}</span>
                </a>
              </li>
            ))}
          </ul>
        </Section>
      ) : null}
      <Section title="History">
        <ul className="rows">
          {[...data.history].reverse().map((entry, index) => (
            <li key={index} className="row">
              <span className="main">
                <span>
                  {entry.from_status ? `${titleCase(entry.from_status)} → ` : ""}
                  {titleCase(entry.to_status)}
                </span>
                {entry.reason ? <span className="sub">{entry.reason}</span> : null}
              </span>
              <span className="meta">{relative(entry.created_at)}</span>
            </li>
          ))}
        </ul>
      </Section>
      {task.source_refs.length > 0 ? <p className="more">Source: {task.source_refs.join(", ")}</p> : null}
    </div>
  );
}
