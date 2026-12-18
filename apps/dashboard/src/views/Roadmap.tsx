import { useState } from "react";

import type { TaskRow } from "../api";
import { MilestoneButton } from "../actions";
import { CliCommand, Empty, Failure, Loading, PageHead, Tabs } from "../components";
import { plural, titleCase } from "../format";
import { href, useApi } from "../hooks";
import { Icons, StatusIcon } from "../icons";
import { matches } from "./Tasks";

interface Phase {
  key: string | null;
  title: string;
  description: string | null;
  tasks: TaskRow[];
}

interface Roadmap {
  phases: Phase[];
  features: { key: string; title: string; maturity: string; tasks: number; done: number }[];
  requirements: { key: string; title: string; status: string }[];
  critical_path?: string[];
}

const ACTIVE = ["running", "verifying", "retrying", "blocked", "failed"];

/** Phases without tasks aren't complete, so they never make the roadmap read as finished. */
export function roadmapLede(milestones: { title: string; tasks: { status: string }[] }[]): string {
  if (milestones.length === 0) return "Phases and features for this project.";
  const current = milestones.find((phase) => phase.tasks.some((t) => t.status !== "completed"));
  if (current) return `Now working through ${current.title}.`;
  const empty = milestones.filter((phase) => phase.tasks.length === 0).length;
  if (empty === milestones.length) return "No tasks are in a phase yet.";
  return empty > 0 ? "Every phase with tasks is complete." : "Every phase is complete.";
}

export function phaseState(tasks: TaskRow[]): { icon: string; text: string } {
  const done = tasks.filter((t) => t.status === "completed").length;
  if (tasks.length === 0) return { icon: "pending", text: "No tasks" };
  if (done === tasks.length) return { icon: "completed", text: "Finished" };
  if (done === 0 && !tasks.some((t) => ACTIVE.includes(t.status))) return { icon: "pending", text: "Not started" };
  return { icon: "in_progress", text: "In progress" };
}

/** The line under a task title: its state, then the detail that explains it. */
export function taskDetail(task: TaskRow): string {
  if (task.status === "blocked" || task.status === "failed") {
    return task.blocked_reason ? `${titleCase(task.status)} · ${task.blocked_reason}` : titleCase(task.status);
  }
  if (task.readiness === "blocked_by_dependency" || task.readiness === "waiting_on_dependencies") {
    return task.depends_on.length > 0 ? `Waiting for ${task.depends_on.join(", ")}` : "Waiting for dependencies";
  }
  if (task.status === "completed") return task.completion_source === "verified" ? "Done · verified" : "Done";
  if (task.status === "pending" && task.readiness === "ready") return "Ready";
  return titleCase(task.status);
}

function taskIcon(task: TaskRow): string {
  if (task.status === "retrying") return "running";
  if (task.readiness === "blocked_by_dependency") return "blocked";
  return task.status;
}

function PhaseTasks({ slug, tasks, critical }: { slug: string; tasks: TaskRow[]; critical: Set<string> }) {
  return (
    <ul className="rows nested">
      {tasks.map((task) => {
        const detail = taskDetail(task);
        const tone = task.status === "blocked" || task.status === "failed" ? "sub clamp tone-blocked" : "sub clamp";
        return (
          <li key={task.key}>
            <a className="row clickable roadmap-task" href={href({ view: "project", slug, tab: "tasks", item: task.key })}>
              <StatusIcon state={taskIcon(task)} />
              <span className="key">{task.key}</span>
              <span className="main">
                <span className="wrap">{task.title}</span>
                <span className={tone} title={detail}>
                  {detail}
                </span>
              </span>
              {critical.has(task.key) && task.status !== "completed" ? <span className="meta">Critical path</span> : null}
            </a>
          </li>
        );
      })}
    </ul>
  );
}

export function pendingDependencies(tasks: TaskRow[]) {
  const pending = tasks.filter((task) => !["completed", "cancelled"].includes(task.status));
  const byKey = new Map(pending.map((task) => [task.key, task]));
  const groups = new Map<TaskRow, TaskRow[]>();
  for (const task of pending) {
    for (const key of new Set(task.depends_on)) {
      const prerequisite = byKey.get(key);
      if (!prerequisite) continue;
      const group = groups.get(prerequisite) ?? [];
      group.push(task);
      groups.set(prerequisite, group);
    }
  }
  return [...groups].sort(([, a], [, b]) => b.length - a.length);
}

function Dependencies({ slug, tasks, critical }: { slug: string; tasks: TaskRow[]; critical: Set<string> }) {
  const groups = pendingDependencies(tasks);
  if (!groups.length) return <Empty title="No open dependencies"><p>No open task depends on another open task.</p></Empty>;
  return (
    <ul className="rows">
      {groups.map(([parent, children]) => (
        <li key={parent.key}>
          <a className="row clickable" href={href({ view: "project", slug, tab: "tasks", item: parent.key })}>
            <StatusIcon state={taskIcon(parent)} />
            <span className="key">{parent.key}</span>
            <span className="main">
              <span className="wrap strong">{parent.title}</span>
              <span className="sub">{plural(children.length, "direct dependent")}</span>
            </span>
          </a>
          <PhaseTasks slug={slug} tasks={children} critical={critical} />
        </li>
      ))}
    </ul>
  );
}

export function RoadmapView({ slug }: { slug: string }) {
  const { data, error, loading } = useApi<Roadmap>(`/projects/${encodeURIComponent(slug)}/roadmap`);
  const [tab, setTab] = useState<"phases" | "features" | "dependencies">("phases");
  const [open, setOpen] = useState<Record<string, boolean>>({});
  const [filter, setFilter] = useState("");
  const [hideDone, setHideDone] = useState(false);
  if (error) return <Failure error={error} />;
  if (loading && !data) return <Loading />;
  if (!data) return null;
  const milestones = data.phases.filter((phase) => phase.key !== null);
  const current = milestones.find((phase) => phase.tasks.some((t) => t.status !== "completed"));
  const critical = new Set(data.critical_path ?? []);
  const filtering = filter.trim() !== "" || hideDone;
  const visible = data.phases
    .map((phase) => ({ ...phase, shown: phase.tasks.filter((task) => matches(task, filter) && !(hideDone && task.status === "completed")) }))
    .filter((phase) => !filtering || phase.shown.length > 0);
  const phaseKey = (phase: Phase) => phase.key ?? "unscheduled";
  const isOpen = (key: string) => open[key] ?? (filter.trim() !== "" || key === (current?.key ?? ""));
  const setAll = (value: boolean) => setOpen(Object.fromEntries(data.phases.map((phase) => [phaseKey(phase), value])));
  return (
    <div className="page">
      <PageHead
        title="Roadmap"
        lede={roadmapLede(milestones)}
        action={<MilestoneButton slug={slug} />}
      />
      <Tabs value={tab} onChange={setTab} options={[{ value: "phases", label: "Phases" }, { value: "features", label: "Features" }, { value: "dependencies", label: "Dependencies" }]} />
      {tab === "dependencies" ? (
        <Dependencies slug={slug} tasks={data.phases.flatMap((phase) => phase.tasks)} critical={critical} />
      ) : tab === "phases" ? (
        milestones.length === 0 ? (
          <Empty title="No roadmap yet">
            <p>Small projects do not need one. If this project has phases, add milestones above or import them from a roadmap or guide.</p>
            <CliCommand command={`agent-runner -p ${slug} plan --import ROADMAP.md`} />
          </Empty>
        ) : (
          <>
            <div className="toolbar">
              <label className="input">
                <Icons.search />
                <input type="search" value={filter} onChange={(event) => setFilter(event.target.value)} placeholder="Filter tasks, for example “status:blocked”" aria-label="Filter roadmap tasks" />
              </label>
              <label className="check">
                <input type="checkbox" checked={hideDone} onChange={(event) => setHideDone(event.target.checked)} />
                Hide done
              </label>
              <span className="toolbar-end">
                <button type="button" className="link" onClick={() => setAll(true)}>
                  Expand all
                </button>
                <button type="button" className="link" onClick={() => setAll(false)}>
                  Collapse all
                </button>
              </span>
            </div>
            {visible.length === 0 ? <p className="more">No tasks match this filter.</p> : null}
            <ul className="rows">
              {visible.map((phase) => {
                const key = phaseKey(phase);
                const state = phaseState(phase.tasks);
                const done = phase.tasks.filter((t) => t.status === "completed").length;
                const expanded = isOpen(key);
                return (
                  <li key={key}>
                    <div className="row tall phase-row">
                      <button type="button" className="disclosure" aria-expanded={expanded} onClick={() => setOpen({ ...open, [key]: !expanded })} aria-label={`${expanded ? "Collapse" : "Expand"} ${phase.title}`}>
                        <Icons.chevron open={expanded} />
                      </button>
                      <StatusIcon state={state.icon} />
                      <span className="main">
                        <span className="wrap strong">{phase.title}</span>
                        <span className="sub">
                          {state.text}
                          {filtering && phase.shown.length !== phase.tasks.length ? ` · ${plural(phase.shown.length, "match", "matches")}` : ""}
                        </span>
                      </span>
                      <span className="phase-progress">
                        <span className="meta">
                          {done}/{phase.tasks.length}
                        </span>
                        <progress max={Math.max(phase.tasks.length, 1)} value={done} aria-label={`${done} of ${phase.tasks.length} tasks done`} />
                      </span>
                      {phase.key ? <MilestoneButton slug={slug} milestone={{ key: phase.key, title: phase.title, description: phase.description }} /> : null}
                    </div>
                    {expanded ? <PhaseTasks slug={slug} tasks={phase.shown} critical={critical} /> : null}
                  </li>
                );
              })}
            </ul>
          </>
        )
      ) : data.features.length === 0 ? (
        <Empty title="No features tracked">
          <p>Features record what exists and how well it is proven, separately from individual tasks.</p>
          <CliCommand command={`agent-runner -p ${slug} feature add "<feature>"`} />
        </Empty>
      ) : (
        <ul className="rows">
          {data.features.map((feature) => (
            <li key={feature.key} className="row">
              <StatusIcon state={["verified", "production_ready", "functional"].includes(feature.maturity) ? "completed" : feature.maturity === "broken" ? "failed" : feature.maturity === "planned" || feature.maturity === "missing" ? "pending" : "in_progress"} />
              <span className="key">{feature.key}</span>
              <span className="main wrap">{feature.title}</span>
              <span className="meta">
                {titleCase(feature.maturity)}
                {feature.tasks > 0 ? ` · ${feature.done}/${feature.tasks} tasks` : ""}
              </span>
            </li>
          ))}
        </ul>
      )}
      {tab === "features" && data.requirements.length > 0 ? (
        <p className="more">{data.requirements.filter((r) => r.status === "proposed").length} proposed requirements wait for review (`agent-runner plan`).</p>
      ) : null}
    </div>
  );
}
