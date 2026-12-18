import { usageByModel } from "../usage";
import { useState } from "react";

import type { ActivityEvent, Session } from "../api";
import { Empty, Failure, Loading, PageHead, Section } from "../components";
import { compactNumber, duration, plural, relative, titleCase } from "../format";
import { type DiffFile, type SessionDiff, patchLines, patchesByFile } from "../diff";
import { href, useApi, useSessionEvents } from "../hooks";
import { Icons, ProviderBadge } from "../icons";
import { type TimelineEntry, buildTimeline, lineCount } from "../timeline";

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
      {sessions.length > 0 && (
        <Section title="Usage by model">
          <p className="sub">Totals cover loaded sessions. Fractions show how many sessions reported tokens or cost. Success rates exclude active sessions.</p>
          <ul>
            {usageByModel(sessions).map((row) => (
              <li className="row tall" key={JSON.stringify([row.provider, row.model])}>
                <ProviderBadge provider={row.provider} />
                <span className="main">
                  <span className="title">{row.model ?? "Unknown model"} · {plural(row.count, "session")}</span>
                  <span className="sub">{row.finished ? `${row.succeeded}/${row.finished} succeeded` : "In progress"} · {row.measured ? `${compactNumber(row.input)} in · ${compactNumber(row.output)} out (${row.measured}/${row.count})` : "Tokens unavailable"}</span>
                </span>
                <span className="meta">{row.priced ? `$${row.cost.toFixed(2)} (${row.priced}/${row.count})` : "Cost unavailable"}</span>
              </li>
            ))}
          </ul>
        </Section>
      )}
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

function time(iso: string): string {
  return new Date(iso).toLocaleTimeString(undefined, { hour: "2-digit", minute: "2-digit", second: "2-digit" });
}

function CommandOutput({ entry, live, provider }: { entry: Extract<TimelineEntry, { type: "command" }>; live: boolean; provider: string }) {
  if (entry.output === null) {
    if (live) return <span className="sub">No output yet</span>;
    return <span className="sub">{entry.recorded ? `Output not reported by ${titleCase(provider)}` : "Output not recorded for this session"}</span>;
  }
  if (entry.output.trim() === "") return <span className="sub">No output</span>;
  return (
    <details className="output" open={entry.failed}>
      <summary>Output, {plural(lineCount(entry.output), "line")}</summary>
      <pre>{entry.output}</pre>
    </details>
  );
}

function TimelineRow({ entry, live, provider }: { entry: TimelineEntry; live: boolean; provider: string }) {
  switch (entry.type) {
    case "message":
      return (
        <li className="row step">
          <span className="key">Agent</span>
          <span className="main prose-text">{entry.text}</span>
          <span className="meta">{time(entry.at)}</span>
        </li>
      );
    case "command":
      return (
        <li className="row step">
          <span className="key">Command</span>
          <span className="main">
            <code className="command">{entry.command}</code>
            <CommandOutput entry={entry} live={live} provider={provider} />
          </span>
          <span className={`meta ${entry.failed ? "tone-blocked" : ""}`}>
            {entry.exitCode !== null ? `exit ${entry.exitCode} · ` : entry.failed ? "failed · " : ""}
            {time(entry.at)}
          </span>
        </li>
      );
    case "tool":
      return (
        <li className="row step">
          <span className="key">Tool</span>
          <span className="main wrap">{entry.text}</span>
          <span className="meta">{time(entry.at)}</span>
        </li>
      );
    case "file":
      return (
        <li className="row step">
          <span className="key">Edited</span>
          <span className="main mono wrap">{entry.path}</span>
          <span className="meta">{time(entry.at)}</span>
        </li>
      );
    case "notice":
      return (
        <li className="row step">
          <span className="key">{entry.label}</span>
          <span className={`main wrap ${entry.alert ? "tone-blocked" : ""}`}>{entry.text}</span>
          <span className="meta">{time(entry.at)}</span>
        </li>
      );
  }
}

function SessionActivity({ session }: { session: Session }) {
  const { events, error, loaded } = useSessionEvents(session.id);
  const live = session.status === "running";
  const entries = buildTimeline(events);
  if (error && events.length === 0) return <Failure error={error} />;
  return (
    <Section
      title="Activity"
      count={entries.length}
      action={
        live && entries.length > 10 ? (
          <button type="button" className="button quiet" onClick={() => document.getElementById("session-end")?.scrollIntoView({ behavior: "smooth" })}>
            Latest
          </button>
        ) : undefined
      }
    >
      {!loaded ? <Loading /> : null}
      {loaded && entries.length === 0 ? (
        <p className="note">
          {session.origin === "hook"
            ? "Sessions started directly in the agent record their start, end and token usage, not individual steps."
            : live
              ? "Nothing reported yet."
              : "This session recorded no activity."}
        </p>
      ) : null}
      <ul className="rows timeline">
        {entries.map((entry) => (
          <TimelineRow key={entry.id} entry={entry} live={live} provider={session.provider} />
        ))}
      </ul>
      {live ? <p className="note">Live. New steps appear as the agent reports them.</p> : null}
      <span id="session-end" />
    </Section>
  );
}

function lineCounts(file: DiffFile) {
  if (file.additions === null || file.deletions === null) return <span className="side">Binary</span>;
  return (
    <span className="side counts">
      <span className="added">+{file.additions}</span> <span className="removed">-{file.deletions}</span>
    </span>
  );
}

function FileChange({ file, section }: { file: DiffFile; section: string | undefined }) {
  const [open, setOpen] = useState(false);
  if (section === undefined) {
    return (
      <li className="row">
        <span className="title mono">{file.path}</span>
        {lineCounts(file)}
      </li>
    );
  }
  return (
    <li className="row change">
      <details onToggle={(event) => setOpen(event.currentTarget.open)}>
        <summary>
          <span className="title mono">{file.path}</span>
          {lineCounts(file)}
        </summary>
        {open ? (
          <pre className="patch">
            {patchLines(section).map((line, index) => (
              <span key={index} className={`patch-${line.kind}`}>
                {line.text}
                {"\n"}
              </span>
            ))}
          </pre>
        ) : null}
      </details>
    </li>
  );
}

function SessionChanges({ session }: { session: Session }) {
  const live = session.status === "running";
  const { data, error } = useApi<SessionDiff>(live ? null : `/sessions/${encodeURIComponent(session.id)}/diff`);
  if (live) {
    return (
      <Section title="Changes">
        <p className="note">Changes are shown when the session ends.</p>
      </Section>
    );
  }
  if (error) return <Failure error={error} />;
  if (!data) return null;
  if (data.unavailable !== null) {
    if (session.files_changed.length === 0) return null;
    return (
      <Section title="Files changed" count={session.files_changed.length}>
        <p className="note">{data.unavailable}</p>
        <ul className="rows">
          {session.files_changed.map((file) => (
            <li key={file} className="row mono">
              {file}
            </li>
          ))}
        </ul>
      </Section>
    );
  }
  const sections = patchesByFile(data.patch);
  return (
    <Section title="Changes" count={data.files.length}>
      {data.files.length === 0 ? <p className="note">The session didn't change any files.</p> : null}
      <ul className="rows changes">
        {data.files.map((file) => (
          <FileChange key={file.path} file={file} section={sections.get(file.path)} />
        ))}
      </ul>
      {data.truncated ? (
        <p className="note">
          The diff is too long to show in full. <code>agent-runner session diff {session.id.slice(0, 8)}</code> prints all of it.
        </p>
      ) : null}
    </Section>
  );
}

export function SessionDetail({ id }: { id: string }) {
  const { data, error, loading } = useApi<{ session: Session; project: string }>(`/sessions/${encodeURIComponent(id)}`);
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
      <SessionChanges session={session} />
      <SessionActivity session={session} />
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
