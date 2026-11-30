import { useState, type ReactNode } from "react";

import type { ApiError } from "./api";
import { StatusIcon } from "./icons";

const statusLabels: Record<string, string> = {
  needs_you: "Needs you",
  working: "Working",
  waiting: "Waiting",
  paused: "Paused",
  quiet: "Quiet",
  missing: "Missing",
};

export function ProjectStatusLabel({ status }: { status: string }) {
  return (
    <span className={`status ${status}`}>
      <StatusIcon state={status === "quiet" || status === "paused" ? "idle" : status} />
      <span className="label">{statusLabels[status] ?? status}</span>
    </span>
  );
}

export function PageHead({ title, lede, action }: { title: string; lede?: ReactNode; action?: ReactNode }) {
  return (
    <header className="page-head">
      <div>
        <h1>{title}</h1>
        {lede ? <p className="lede">{lede}</p> : null}
      </div>
      {action}
    </header>
  );
}

export function CliCommand({ command }: { command: string }) {
  const [copied, setCopied] = useState(false);
  return (
    <span className="cli">
      <span>{command}</span>
      <button
        type="button"
        onClick={() => {
          void navigator.clipboard?.writeText(command).then(() => {
            setCopied(true);
            window.setTimeout(() => setCopied(false), 1500);
          });
        }}
      >
        {copied ? "Copied" : "Copy"}
      </button>
    </span>
  );
}

export function CliAction({ label, command, explanation, quiet = false }: { label: string; command: string; explanation: string; quiet?: boolean }) {
  const [open, setOpen] = useState(false);
  return (
    <div className="anchor">
      <button type="button" className={quiet ? "button quiet" : "button"} aria-expanded={open} onClick={() => setOpen((value) => !value)}>
        {label}
      </button>
      {open ? (
        <div className="popover" role="dialog" aria-label={label}>
          <p className="note">{explanation}</p>
          <CliCommand command={command} />
        </div>
      ) : null}
    </div>
  );
}

export function Section({ title, count, action, children }: { title: string; count?: number; action?: ReactNode; children: ReactNode }) {
  return (
    <section className="section">
      <div className="section-head">
        <h2>
          {title}
          {count !== undefined ? <span className="count">{count}</span> : null}
        </h2>
        {action}
      </div>
      {children}
    </section>
  );
}

export function Empty({ title, children }: { title: string; children: ReactNode }) {
  return (
    <div className="empty">
      <h2>{title}</h2>
      {children}
    </div>
  );
}

export function Loading() {
  return (
    <div aria-busy="true" aria-label="Loading">
      <div className="skeleton" />
      <div className="skeleton" />
      <div className="skeleton" />
    </div>
  );
}

export function Failure({ error }: { error: ApiError }) {
  if (error.status === 401) {
    return (
      <Empty title="This dashboard session has expired">
        <p>Open the dashboard through the link that the command prints.</p>
        <CliCommand command="agent-runner dashboard" />
      </Empty>
    );
  }
  if (error.status === 0) {
    return (
      <Empty title="Agent Runner is not responding">
        <p>The dashboard server stopped. Agent runs are not affected; start the server again to see them.</p>
        <CliCommand command="agent-runner dashboard" />
      </Empty>
    );
  }
  if (error.status === 404) {
    return (
      <Empty title="Not found">
        <p>{error.message}</p>
      </Empty>
    );
  }
  return (
    <Empty title="Something went wrong">
      <p>{error.message}</p>
    </Empty>
  );
}

export function Tabs<T extends string>({ value, options, onChange }: { value: T; options: { value: T; label: string }[]; onChange: (value: T) => void }) {
  return (
    <div className="tabs" role="tablist">
      {options.map((option) => (
        <button key={option.value} type="button" role="tab" aria-selected={option.value === value} onClick={() => onChange(option.value)}>
          {option.label}
        </button>
      ))}
    </div>
  );
}
