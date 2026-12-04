import type { ProjectDetails, UsageTotals } from "../api";
import { EditProjectButton, NewTaskButton, RestoreProjectButton, RunControls, StartRunButton } from "../actions";
import { CliAction, CliCommand, Failure, Loading, PageHead, Section } from "../components";
import { compactNumber, duration, plural, priorityLabel, relative, titleCase } from "../format";
import { href, useApi } from "../hooks";
import { ProviderBadge, StatusIcon } from "../icons";

export function eventState(kind: string): string {
  if (kind === "task.completed" || kind === "git.commit") return "completed";
  if (kind === "task.attempt_failed" || kind === "task.blocked" || kind === "run.interrupted") return "failed";
  return "waiting";
}

type VerificationFacts = { gates: number; gates_trusted: boolean; checks: number; failing_checks: number };

export function verificationLabel(about: VerificationFacts): string {
  if (about.gates === 0) return "None configured";
  if (!about.gates_trusted) return "Not approved";
  if (about.checks === 0) return `${about.gates} ${about.gates === 1 ? "gate" : "gates"}, not run yet`;
  if (about.failing_checks > 0) return `${about.failing_checks} failing`;
  return "Passing";
}

function verificationBlocked(about: VerificationFacts): boolean {
  return (about.gates > 0 && !about.gates_trusted) || about.failing_checks > 0;
}

export function phaseName(title: string): string {
  return title.replace(/^(phase|milestone|stage)\s*\d+\s*[—:–-]\s*/i, "").replace(/\s*\(§[^)]*\)\s*$/, "").trim() || title;
}

function Phases({ details }: { details: ProjectDetails }) {
  const phases = details.phases.filter((phase) => phase.total > 0);
  if (phases.length === 0) return null;
  const currentIndex = Math.max(0, phases.findIndex((phase) => phase.done < phase.total));
  const current = phases[currentIndex] ?? phases[0];
  const compact = phases.length > 6;
  return (
    <section className="section">
      <h2>
        Phase {currentIndex + 1} of {phases.length}: {phaseName(current?.title ?? "")}
      </h2>
      {compact && current ? (
        <div className="phases compact" role="img" aria-label={`${phases.filter((p) => p.done >= p.total).length} of ${phases.length} phases done`}>
          {phases.map((phase) => (
            <div className="phase" key={phase.key} title={`${phaseName(phase.title)}: ${phase.done} of ${phase.total}`}>
              <progress value={phase.done} max={phase.total} />
            </div>
          ))}
        </div>
      ) : null}
      {compact && current ? <p className="note">{current.done} of {current.total} tasks in this phase · {phases.filter((p) => p.done >= p.total).length} of {phases.length} phases done</p> : null}
      <div className={compact ? "phases hidden" : "phases"}>
        {phases.map((phase, index) => {
          const done = phase.done >= phase.total;
          const state = done ? "Done" : phase.done === 0 && index > currentIndex ? "Not started" : `${phase.done} of ${phase.total} tasks`;
          return (
            <div className="phase" key={phase.key}>
              <progress value={phase.done} max={phase.total} aria-label={`${phase.title}: ${state}`} />
              <div className={`name${index === currentIndex ? " current" : ""}`}>{phaseName(phase.title)}</div>
              <div className="state">{state}</div>
            </div>
          );
        })}
      </div>
      {details.features.total > 0 ? (
        <p className="note">
          {details.features.verified} of {details.features.total} features are verified by tests or review.
        </p>
      ) : null}
    </section>
  );
}

export function OverviewView({ slug }: { slug: string }) {
  const { data, error, loading } = useApi<ProjectDetails>(`/projects/${encodeURIComponent(slug)}`);
  if (error) return <Failure error={error} />;
  if (loading && !data) return <Loading />;
  if (!data) return null;
  const { summary } = data;
  const tasksLink = href({ view: "project", slug, tab: "tasks" });
  return (
    <div className="page wide">
      <PageHead
        title={summary.name}
        lede={summary.state === "archived" ? "Archived. Its tasks and history are kept, and it can't start runs until you restore it." : summary.description || summary.root}
        action={
          summary.state === "archived" ? (
            <RestoreProjectButton slug={summary.slug} />
          ) : (
            <span className="confirm">
              <EditProjectButton slug={summary.slug} name={summary.name} description={summary.description} root={summary.root} />
              <NewTaskButton slug={summary.slug} quiet />
              <StartRunButton slug={summary.slug} milestones={data.phases} />
            </span>
          )
        }
      />
      <div className="columns">
        <div>
          <Phases details={data} />
          {data.blocked.length > 0 ? (
            <Section title="Blocked">
              <ul className="rows">
                {data.blocked.map((task) => (
                  <li key={task.key} className="row tall">
                    <StatusIcon state={task.status} />
                    <a className="main" href={href({ view: "project", slug, tab: "tasks", item: task.key })}>
                      <div className="title">{task.title}</div>
                      <div className="sub">
                        {task.reason ?? (task.status === "failed" ? "Failed after its retries." : "Blocked.")}
                        {task.holds > 0 ? ` This holds up ${plural(task.holds, "other task")}.` : ""}
                      </div>
                    </a>
                    <CliAction quiet label="Decide" command={`agent-runner -p ${slug} task reopen ${task.key}`} explanation="Resolve the blocker, then reopen the task so it can be scheduled again." />
                  </li>
                ))}
              </ul>
            </Section>
          ) : null}
          {data.runs.length > 0 ? (
            <Section title="Runs" count={data.runs.length}>
              <ul className="rows">
                {data.runs.map((run) => (
                  <RunControls key={`${run.id}-${run.status}-${run.stop_requested}-${run.pause_requested}`} run={run} />
                ))}
              </ul>
            </Section>
          ) : null}
          <Section title="Working now" action={<a className="link" href={href({ view: "project", slug, tab: "sessions" })}>All sessions</a>}>
            {data.working.length === 0 ? (
              <p className="more">No agent is working on this project right now.</p>
            ) : (
              <ul className="rows">
                {data.working.map((task) => (
                  <li key={task.key} className="row tall">
                    <ProviderBadge provider={task.provider} />
                    <a className="main" href={href({ view: "project", slug, tab: "tasks", item: task.key })}>
                      <div className="title">{task.title}</div>
                      <div className="sub">{task.attempt > 1 ? `Attempt ${task.attempt}` : task.key}</div>
                    </a>
                    <span className={`status ${task.status}`}>{task.status === "retrying" ? "Retrying" : task.status === "verifying" ? "Verifying" : "Working"}</span>
                    <span className="meta">{duration(task.started_at)}</span>
                  </li>
                ))}
              </ul>
            )}
          </Section>
          <Section title="Next up" action={<a className="link" href={tasksLink}>All tasks</a>}>
            {data.next.length === 0 ? (
              <p className="more">Nothing is ready to start.</p>
            ) : (
              <ul className="rows">
                {data.next.map((task) => (
                  <li key={task.key}>
                    <a className="row clickable" href={href({ view: "project", slug, tab: "tasks", item: task.key })}>
                      <StatusIcon state="pending" />
                      <span className="key">{task.key}</span>
                      <span className="main">{task.title}</span>
                      <span className="meta">{priorityLabel(task.priority)}</span>
                    </a>
                  </li>
                ))}
              </ul>
            )}
          </Section>
          {summary.tasks.total === 0 ? (
            <section className="section">
              <p className="more">This project has no tasks yet. Add one, or import a plan:</p>
              <CliCommand command={`agent-runner -p ${slug} plan --import ROADMAP.md`} />
            </section>
          ) : null}
        </div>
        <aside>
          <div className="section-head">
            <h2>Recently</h2>
            <a className="link" href="#/activity">Activity</a>
          </div>
          {data.recently.length === 0 ? (
            <p className="more">Nothing recorded yet.</p>
          ) : (
            <ul className="timeline">
              {data.recently.map((event, index) => (
                <li key={index}>
                  <StatusIcon state={eventState(event.kind)} />
                  <div>
                    {event.message}
                    <time dateTime={event.at}>{relative(event.at)}</time>
                  </div>
                </li>
              ))}
            </ul>
          )}
          <h2 className="section">About</h2>
          <ul className="facts">
            <li>
              <span>Verification</span>
              <span className={verificationBlocked(data.about) ? "tone-blocked" : undefined}>{verificationLabel(data.about)}</span>
            </li>
            <li>
              <span>Repository</span>
              <span>{plural(data.about.repositories, "repo")}</span>
            </li>
            <li>
              <span>Documentation</span>
              <span>{plural(data.about.documents, "file")}</span>
            </li>
            <li>
              <span>Agent usage</span>
              <span>{usageLine(data.about.usage)}</span>
            </li>
            <li>
              <span>Mode</span>
              <span>{titleCase(summary.mode)}</span>
            </li>
          </ul>
          {summary.stack.length > 0 ? <p className="more">{summary.stack.join(", ")}</p> : null}
        </aside>
      </div>
    </div>
  );
}

function usageLine(usage: UsageTotals): string {
  if (usage.sessions_reported === 0) return "None reported";
  const fresh = usage.input_tokens + usage.cache_write_tokens;
  const cached = usage.cache_read_tokens > 0 ? ` · ${compactNumber(usage.cache_read_tokens)} cached` : "";
  return `${compactNumber(fresh)} in · ${compactNumber(usage.output_tokens)} out${cached}`;
}
