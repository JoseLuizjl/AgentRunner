import { useEffect, useRef, useState, type FormEvent, type ReactNode } from "react";

import type { ActiveRun } from "./api";
import { CliCommand } from "./components";
import { relative, titleCase } from "./format";
import { href, useAction } from "./hooks";
import { ProviderBadge } from "./icons";

export const PRIORITIES = ["critical", "high", "medium", "low"] as const;

/** One entry per non-empty line, trimmed. */
export function parseLines(text: string): string[] {
  return text
    .split(/\r?\n/)
    .map((line) => line.trim())
    .filter(Boolean);
}

/** Task keys separated by commas or spaces. */
export function parseKeys(text: string): string[] {
  return text
    .split(/[\s,]+/)
    .map((key) => key.trim().toUpperCase())
    .filter(Boolean);
}

export type StatusAction = "reopen" | "block" | "cancel";

/** What a person may do to a task from the dashboard; a task an agent holds is left alone. */
export function statusActions(status: string, leased: boolean): StatusAction[] {
  if (leased || ["running", "verifying", "retrying"].includes(status)) return [];
  if (status === "pending" || status === "waiting") return ["block", "cancel"];
  if (status === "blocked" || status === "failed") return ["reopen", "cancel"];
  if (status === "cancelled" || status === "completed") return ["reopen"];
  return [];
}

function Dialog({ title, open, onClose, children }: { title: string; open: boolean; onClose: () => void; children: ReactNode }) {
  const ref = useRef<HTMLDialogElement>(null);
  useEffect(() => {
    const dialog = ref.current;
    if (!dialog) return;
    if (open && !dialog.open) dialog.showModal();
    if (!open && dialog.open) dialog.close();
  }, [open]);
  return (
    <dialog ref={ref} className="dialog" aria-label={title} onClose={onClose}>
      <h2>{title}</h2>
      {children}
    </dialog>
  );
}

function Problem({ message }: { message: string | null }) {
  return message ? (
    <p className="form-error" role="alert">
      {message}
    </p>
  ) : null;
}

export function NewTaskButton({ slug }: { slug: string }) {
  const [open, setOpen] = useState(false);
  const [title, setTitle] = useState("");
  const [description, setDescription] = useState("");
  const [priority, setPriority] = useState("medium");
  const [criteria, setCriteria] = useState("");
  const [dependsOn, setDependsOn] = useState("");
  const action = useAction();
  const close = () => {
    setOpen(false);
    action.clear();
  };
  const submit = async (event: FormEvent) => {
    event.preventDefault();
    const result = await action.run<{ task: { key: string } }>("POST", `/projects/${encodeURIComponent(slug)}/tasks`, {
      title,
      description: description.trim() || null,
      priority,
      acceptance_criteria: parseLines(criteria),
      depends_on: parseKeys(dependsOn),
    });
    if (!result) return;
    setTitle("");
    setDescription("");
    setCriteria("");
    setDependsOn("");
    close();
    window.location.hash = href({ view: "project", slug, tab: "tasks", item: result.task.key });
  };
  return (
    <>
      <button type="button" className="button" onClick={() => setOpen(true)}>
        New task
      </button>
      <Dialog title="New task" open={open} onClose={close}>
        <form className="form" onSubmit={(event) => void submit(event)}>
          <label className="field">
            <span>Title</span>
            <input value={title} onChange={(event) => setTitle(event.target.value)} required autoFocus />
          </label>
          <label className="field">
            <span>Description</span>
            <textarea rows={3} value={description} onChange={(event) => setDescription(event.target.value)} />
          </label>
          <label className="field">
            <span>Acceptance criteria, one per line</span>
            <textarea rows={3} value={criteria} onChange={(event) => setCriteria(event.target.value)} />
          </label>
          <div className="field-row">
            <label className="field">
              <span>Priority</span>
              <select value={priority} onChange={(event) => setPriority(event.target.value)}>
                {PRIORITIES.map((value) => (
                  <option key={value} value={value}>
                    {titleCase(value)}
                  </option>
                ))}
              </select>
            </label>
            <label className="field grow">
              <span>Depends on</span>
              <input value={dependsOn} onChange={(event) => setDependsOn(event.target.value)} placeholder="Task keys, for example HEL-3, HEL-4" />
            </label>
          </div>
          <Problem message={action.error} />
          <div className="form-actions">
            <button type="button" className="button quiet" onClick={close}>
              Cancel
            </button>
            <button type="submit" className="button" disabled={action.pending || title.trim() === ""}>
              {action.pending ? "Creating…" : "Create task"}
            </button>
          </div>
          <p className="note">
            From a terminal: <CliCommand command={`agent-runner -p ${slug} task add "<title>" -a "<criterion>"`} />
          </p>
        </form>
      </Dialog>
    </>
  );
}

interface EditableTask {
  key: string;
  title: string;
  description: string | null;
  priority: string;
  status: string;
  lease_owner?: string | null;
}

export function TaskControls({ slug, task }: { slug: string; task: EditableTask }) {
  const [editing, setEditing] = useState(false);
  const [blocking, setBlocking] = useState(false);
  const [confirmCancel, setConfirmCancel] = useState(false);
  const [title, setTitle] = useState(task.title);
  const [description, setDescription] = useState(task.description ?? "");
  const [priority, setPriority] = useState(task.priority);
  const [reason, setReason] = useState("");
  const action = useAction();
  const path = `/projects/${encodeURIComponent(slug)}/tasks/${encodeURIComponent(task.key)}`;
  const actions = statusActions(task.status, Boolean(task.lease_owner));
  const setStatus = async (status: string, why?: string) => {
    const done = await action.run("POST", `${path}/status`, { status, reason: why ?? null });
    if (done) {
      setBlocking(false);
      setConfirmCancel(false);
      setReason("");
    }
  };
  const save = async (event: FormEvent) => {
    event.preventDefault();
    const done = await action.run("PATCH", path, { title, description, priority });
    if (done) setEditing(false);
  };
  if (editing) {
    return (
      <form className="form panel" onSubmit={(event) => void save(event)}>
        <label className="field">
          <span>Title</span>
          <input value={title} onChange={(event) => setTitle(event.target.value)} required />
        </label>
        <label className="field">
          <span>Description</span>
          <textarea rows={4} value={description} onChange={(event) => setDescription(event.target.value)} />
        </label>
        <label className="field">
          <span>Priority</span>
          <select value={priority} onChange={(event) => setPriority(event.target.value)}>
            {PRIORITIES.map((value) => (
              <option key={value} value={value}>
                {titleCase(value)}
              </option>
            ))}
          </select>
        </label>
        <Problem message={action.error} />
        <div className="form-actions">
          <button type="button" className="button quiet" onClick={() => setEditing(false)}>
            Cancel
          </button>
          <button type="submit" className="button" disabled={action.pending || title.trim() === ""}>
            Save
          </button>
        </div>
      </form>
    );
  }
  return (
    <div className="task-controls">
      <div className="toolbar">
        <button type="button" className="button quiet" onClick={() => setEditing(true)}>
          Edit
        </button>
        {actions.includes("reopen") ? (
          <button type="button" className="button quiet" disabled={action.pending} onClick={() => void setStatus("pending")}>
            {task.status === "blocked" || task.status === "failed" ? "Unblock and retry" : "Reopen"}
          </button>
        ) : null}
        {actions.includes("block") ? (
          <button type="button" className="button quiet" aria-expanded={blocking} onClick={() => setBlocking((value) => !value)}>
            Mark blocked
          </button>
        ) : null}
        {actions.includes("cancel") ? (
          confirmCancel ? (
            <span className="confirm">
              Cancel {task.key}?
              <button type="button" className="button danger" disabled={action.pending} onClick={() => void setStatus("cancelled")}>
                Cancel task
              </button>
              <button type="button" className="link" onClick={() => setConfirmCancel(false)}>
                Keep it
              </button>
            </span>
          ) : (
            <button type="button" className="button quiet" onClick={() => setConfirmCancel(true)}>
              Cancel task
            </button>
          )
        ) : null}
        {actions.length === 0 && (task.lease_owner || ["running", "verifying", "retrying"].includes(task.status)) ? <span className="more">An agent is working on this task; stop its run to change its status.</span> : null}
      </div>
      {blocking ? (
        <form
          className="form panel"
          onSubmit={(event) => {
            event.preventDefault();
            void setStatus("blocked", reason);
          }}
        >
          <label className="field">
            <span>What does this task wait for?</span>
            <input value={reason} onChange={(event) => setReason(event.target.value)} required autoFocus />
          </label>
          <div className="form-actions">
            <button type="button" className="button quiet" onClick={() => setBlocking(false)}>
              Cancel
            </button>
            <button type="submit" className="button" disabled={action.pending || reason.trim() === ""}>
              Mark blocked
            </button>
          </div>
        </form>
      ) : null}
      <Problem message={action.error} />
    </div>
  );
}

export function runSentence(run: ActiveRun): string {
  if (run.stop_requested) return "Stopping after the current session";
  if (run.pause_requested) return "Pausing after the current task";
  if (run.status === "waiting") return run.resume_at ? `Waiting until ${new Date(run.resume_at).toLocaleTimeString()}${run.wait_reason ? ` · ${run.wait_reason}` : ""}` : (run.wait_reason ?? "Waiting");
  if (run.status === "running") return `Running since ${relative(run.started_at)}`;
  return titleCase(run.status);
}

export function RunControls({ run }: { run: ActiveRun }) {
  const [confirmStop, setConfirmStop] = useState(false);
  const action = useAction();
  const settled = run.stop_requested;
  return (
    <li className="row tall">
      <ProviderBadge provider={run.provider} />
      <span className="main">
        <span className="wrap">
          {titleCase(run.workflow)} run{run.target_branch ? ` on ${run.target_branch}` : ""}
        </span>
        <span className="sub">
          {runSentence(run)} · {run.tasks_completed} done
        </span>
        {run.status === "paused" || run.status === "interrupted" ? <CliCommand command={`agent-runner resume ${run.id.slice(0, 8)}`} /> : null}
        <Problem message={action.error} />
      </span>
      {settled ? null : confirmStop ? (
        <span className="confirm">
          <button type="button" className="button danger" disabled={action.pending} onClick={() => void action.run("POST", `/runs/${run.id}/stop`, {})}>
            Stop run
          </button>
          <button type="button" className="link" onClick={() => setConfirmStop(false)}>
            Keep running
          </button>
        </span>
      ) : (
        <span className="confirm">
          {run.status !== "paused" && !run.pause_requested ? (
            <button type="button" className="button quiet" disabled={action.pending} onClick={() => void action.run("POST", `/runs/${run.id}/pause`, {})}>
              Pause
            </button>
          ) : null}
          <button type="button" className="button quiet" onClick={() => setConfirmStop(true)}>
            Stop
          </button>
        </span>
      )}
    </li>
  );
}
