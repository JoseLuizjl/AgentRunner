import type { ActivityEvent, Session } from "../api";
import { Empty, Failure, Loading, PageHead, Section } from "../components";
import { compactNumber, duration, relative, titleCase } from "../format";
import { href, useApi } from "../hooks";
import { Icons, ProviderBadge } from "../icons";

const statusTone: Record<string, string> = { running: "working", succeeded: "done", failed: "failed", timed_out: "failed", cancelled: "", interrupted: "failed" };
const statusText: Record<string, string> = { running: "Working", succeeded: "Finished", failed: "Failed", timed_out: "Timed out", cancelled: "Stopped", interrupted: "Interrupted" };

function SessionRow({ session, showProject }: { session: Session; showProject: boolean }) {
  const detail = session.summary ?? session.exit_reason ?? (session.origin === "hook" ? "Started from the agent directly" : "");
  return (
    <li>
      <a className="row tall clickable" href={href({ view: "session", id: session.id })}>
        <ProviderBadge provider={session.provider} />
        <span className="main">
          <span className="title">{session.objective ?? `${titleCase(session.provider)} session`}</span>
          <span className="sub">
            {showProject && session.project ? `${session.project}: ` : ""}
            {detail.length > 140 ? `${detail.slice(0, 140)}…` : detail}
          </span>
        </span>
        <span className={`status ${statusTone[session.status] ?? ""}`}>{statusText[session.status] ?? titleCase(session.status)}</span>
        <span className="meta">{session.status === "running" ? duration(session.started_at) : relative(session.ended_at ?? session.started_at)}</span>
      </a>
    </li>
  );
}

export function SessionsView({ project }: { project?: string }) {
  const path = project ? `/sessions?project=${encodeURIComponent(project)}` : "/sessions";
  const { data, error, loading } = useApi<{ sessions: Session[] }>(path);
  if (error) return <Failure error={error} />;
  if (loading && !data) return <Loading />;
  const sessions = data?.sessions ?? [];
  const now = sessions.filter((s) => s.status === "running");
  const earlier = sessions.filter((s) => s.status !== "running");
  return (
    <div className="page">
      <PageHead title="Sessions" lede="Start and control agents from your terminal." />
      {sessions.length === 0 ? (
        <Empty title="No sessions yet">
          <p>Sessions appear when Agent Runner starts an agent, or when you use Claude Code with the integration installed.</p>
        </Empty>
      ) : null}
      {now.length > 0 ? (
        <Section title="Now">
          <ul className="rows">{now.map((s) => <SessionRow key={s.id} session={s} showProject={!project} />)}</ul>
        </Section>
      ) : null}
      {earlier.length > 0 ? (
        <Section title="Earlier">
          <ul className="rows">{earlier.slice(0, 100).map((s) => <SessionRow key={s.id} session={s} showProject={!project} />)}</ul>
        </Section>
      ) : null}
    </div>
  );
}

interface SessionEvent {
  id: number;
  kind: string;
  message: string;
  created_at: string;
}

export function SessionDetail({ id }: { id: string }) {
  const { data, error, loading } = useApi<{ session: Session; project: string; events: SessionEvent[] }>(`/sessions/${encodeURIComponent(id)}`);
  if (error) return <Failure error={error} />;
  if (loading && !data) return <Loading />;
  if (!data) return null;
  const { session } = data;
  const usage = session.usage;
  const fresh = (usage.input_tokens ?? 0) + (usage.cache_write_tokens ?? 0);
  const cached = usage.cache_read_tokens ? ` · ${compactNumber(usage.cache_read_tokens)} cached` : "";
  return (
    <div className="page">
      <a className="back" href="#/sessions">
        <Icons.back /> Sessions
      </a>
      <PageHead title={session.objective ?? "Session"} lede={`${titleCase(session.provider)}${session.model ? ` · ${session.model}` : ""} · ${data.project}`} />
      <dl className="kv">
        <dt>Status</dt>
        <dd>{statusText[session.status] ?? titleCase(session.status)}</dd>
        <dt>Started</dt>
        <dd>{new Date(session.started_at).toLocaleString()}</dd>
        <dt>Duration</dt>
        <dd>{duration(session.started_at, session.ended_at)}</dd>
        <dt>Tokens</dt>
        <dd>
          {usage.source === "unavailable" ? "Not reported by this provider" : `${compactNumber(fresh)} in · ${compactNumber(usage.output_tokens ?? 0)} out${cached} · ${titleCase(usage.source)}`}
        </dd>
        {usage.cost_usd !== null ? (
          <>
            <dt>Cost estimate</dt>
            <dd>${usage.cost_usd.toFixed(2)} provider-reported list price, not a bill</dd>
          </>
        ) : null}
        {session.exit_reason ? (
          <>
            <dt>Exit</dt>
            <dd>{session.exit_reason}</dd>
          </>
        ) : null}
      </dl>
      {session.summary ? <p>{session.summary}</p> : null}
      {session.files_changed.length > 0 ? (
        <Section title="Files changed" count={session.files_changed.length}>
          <ul className="rows">
            {session.files_changed.map((file) => (
              <li key={file} className="row mono">
                {file}
              </li>
            ))}
          </ul>
        </Section>
      ) : null}
      <Section title="Activity" count={data.events.length}>
        <ul className="rows">
          {data.events.map((event) => (
            <li key={event.id} className="row">
              <span className="key">{event.kind.replace("agent.", "")}</span>
              <span className="main mono">{event.message}</span>
              <span className="meta">{relative(event.created_at)}</span>
            </li>
          ))}
        </ul>
      </Section>
    </div>
  );
}

export function ActivityView() {
  const { data, error, loading } = useApi<{ events: ActivityEvent[] }>("/activity");
  if (error) return <Failure error={error} />;
  if (loading && !data) return <Loading />;
  const events = data?.events ?? [];
  const days = new Map<string, ActivityEvent[]>();
  events.forEach((event) => {
    const day = new Date(event.at).toLocaleDateString(undefined, { weekday: "long", day: "numeric", month: "long" });
    days.set(day, [...(days.get(day) ?? []), event]);
  });
  return (
    <div className="page">
      <PageHead title="Activity" lede="What happened across your projects." />
      {events.length === 0 ? (
        <Empty title="Nothing yet">
          <p>Runs, sessions and checkpoints appear here as they happen.</p>
        </Empty>
      ) : null}
      {[...days.entries()].map(([day, items]) => (
        <Section key={day} title={day}>
          <ul className="rows">
            {items.map((event) => (
              <li key={event.id}>
                <a className="row clickable" href={event.project ? href({ view: "project", slug: event.project, tab: "overview" }) : "#/activity"}>
                  <span className="key">{new Date(event.at).toLocaleTimeString(undefined, { hour: "2-digit", minute: "2-digit" })}</span>
                  <span className="main">
                    <span className="title">{event.message}</span>
                    <span className="sub">
                      {event.project ? `${event.project} · ` : ""}
                      {event.kind}
                    </span>
                  </span>
                </a>
              </li>
            ))}
          </ul>
        </Section>
      ))}
    </div>
  );
}
