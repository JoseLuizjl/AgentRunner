import { useState } from "react";

import { CliAction, CliCommand, Empty, Failure, Loading, PageHead, Tabs } from "../components";
import { titleCase } from "../format";
import { href, useApi } from "../hooks";
import { Icons, StatusIcon } from "../icons";

interface PhaseTask {
  key: string;
  title: string;
  status: string;
  blocked_reason: string | null;
}

interface Roadmap {
  phases: { key: string | null; title: string; description: string | null; tasks: PhaseTask[] }[];
  features: { key: string; title: string; maturity: string; tasks: number; done: number }[];
  requirements: { key: string; title: string; status: string }[];
}

function phaseState(tasks: PhaseTask[]): { icon: string; text: string } {
  const done = tasks.filter((t) => t.status === "completed").length;
  if (tasks.length === 0) return { icon: "pending", text: "No tasks" };
  if (done === tasks.length) return { icon: "completed", text: `${tasks.length} tasks, finished` };
  if (done === 0 && !tasks.some((t) => ["running", "verifying", "retrying", "blocked", "failed"].includes(t.status))) return { icon: "pending", text: "Not started" };
  return { icon: "in_progress", text: `${done} of ${tasks.length} tasks` };
}

export function RoadmapView({ slug }: { slug: string }) {
  const { data, error, loading } = useApi<Roadmap>(`/projects/${encodeURIComponent(slug)}/roadmap`);
  const [tab, setTab] = useState<"phases" | "features">("phases");
  const [open, setOpen] = useState<Record<string, boolean>>({});
  if (error) return <Failure error={error} />;
  if (loading && !data) return <Loading />;
  if (!data) return null;
  const milestones = data.phases.filter((phase) => phase.key !== null);
  const current = milestones.find((phase) => phase.tasks.some((t) => t.status !== "completed"));
  const isOpen = (key: string) => open[key] ?? key === (current?.key ?? "");
  return (
    <div className="page">
      <PageHead
        title="Roadmap"
        lede={current ? `Now working through ${current.title}.` : milestones.length > 0 ? "Every phase is complete." : "Phases and features for this project."}
        action={<CliAction label="New milestone" command={`agent-runner -p ${slug} milestone add "<title>"`} explanation="Milestones group tasks into phases. Importing a roadmap with `plan --import` creates them from your headings." />}
      />
      <Tabs value={tab} onChange={setTab} options={[{ value: "phases", label: "Phases" }, { value: "features", label: "Features" }]} />
      {tab === "phases" ? (
        milestones.length === 0 ? (
          <Empty title="No roadmap yet">
            <p>Small projects do not need one. If this project has phases, import them from a roadmap or guide.</p>
            <CliCommand command={`agent-runner -p ${slug} plan --import ROADMAP.md`} />
          </Empty>
        ) : (
          <ul className="rows">
            {data.phases.map((phase) => {
              const key = phase.key ?? "unscheduled";
              const state = phaseState(phase.tasks);
              const expanded = isOpen(key);
              return (
                <li key={key}>
                  <div className="row tall">
                    <button type="button" className="disclosure" aria-expanded={expanded} onClick={() => setOpen({ ...open, [key]: !expanded })} aria-label={`${expanded ? "Collapse" : "Expand"} ${phase.title}`}>
                      <Icons.chevron open={expanded} />
                    </button>
                    <StatusIcon state={state.icon} />
                    <span className="main title">{phase.title}</span>
                    <span className="meta">{state.text}</span>
                  </div>
                  {expanded ? (
                    <ul className="rows nested">
                      {phase.tasks.map((task) => (
                        <li key={task.key}>
                          <a className="row clickable" href={href({ view: "project", slug, tab: "tasks", item: task.key })}>
                            <StatusIcon state={task.status === "retrying" ? "running" : task.status} />
                            <span className="main">{task.title}</span>
                            <span className={task.status === "blocked" ? "meta tone-blocked" : "meta"}>{task.blocked_reason ?? titleCase(task.status)}</span>
                          </a>
                        </li>
                      ))}
                    </ul>
                  ) : null}
                </li>
              );
            })}
          </ul>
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
              <span className="main">{feature.title}</span>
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
