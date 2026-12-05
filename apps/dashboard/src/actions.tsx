import { useEffect, useRef, useState, type FormEvent, type ReactNode } from "react";

import type { ActiveRun } from "./api";
import { CliCommand } from "./components";
import { relative, titleCase } from "./format";
import { href, useAction, useApi } from "./hooks";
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

export function NewTaskButton({ slug, quiet = false }: { slug: string; quiet?: boolean }) {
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
      <button type="button" className={quiet ? "button quiet" : "button"} onClick={() => setOpen(true)}>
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
  /** The milestone key, or an empty string. */
  milestone: string;
}

export function TaskControls({ slug, task }: { slug: string; task: EditableTask }) {
  const [editing, setEditing] = useState(false);
  const [blocking, setBlocking] = useState(false);
  const [confirmCancel, setConfirmCancel] = useState(false);
  const [title, setTitle] = useState(task.title);
  const [description, setDescription] = useState(task.description ?? "");
  const [priority, setPriority] = useState(task.priority);
  const [milestone, setMilestone] = useState(task.milestone);
  const [reason, setReason] = useState("");
  const project = useApi<{ phases: { key: string; title: string }[] }>(editing ? `/projects/${encodeURIComponent(slug)}` : null);
  const phases = project.data?.phases ?? [];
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
    const done = await action.run("PATCH", path, { title, description, priority, ...(milestone !== task.milestone ? { milestone } : {}) });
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
            <span>Milestone</span>
            <select value={milestone} onChange={(event) => setMilestone(event.target.value)}>
              <option value="">None</option>
              {task.milestone && !phases.some((phase) => phase.key === task.milestone) ? <option value={task.milestone}>{task.milestone}</option> : null}
              {phases.map((phase) => (
                <option key={phase.key} value={phase.key}>
                  {phase.key} {phase.title}
                </option>
              ))}
            </select>
          </label>
        </div>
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

export interface StartRunForm {
  provider: string;
  scope: "next" | "tasks" | "milestone";
  tasks: string;
  milestone: string;
  maxTasks: string;
  mode: "" | "native" | "task" | "managed";
  isolate: boolean;
}

export function startRunBody(form: StartRunForm): Record<string, unknown> {
  const maxTasks = Number.parseInt(form.maxTasks, 10);
  return {
    ...(form.provider ? { provider: form.provider } : {}),
    ...(form.scope === "tasks" ? { tasks: parseKeys(form.tasks) } : {}),
    ...(form.scope === "milestone" && form.milestone ? { milestone: form.milestone } : {}),
    ...(Number.isFinite(maxTasks) && maxTasks > 0 ? { max_tasks: maxTasks } : {}),
    ...(form.mode ? { mode: form.mode } : {}),
    isolate: form.isolate,
  };
}

/** The terminal command that starts the same run. */
export function startRunCommand(slug: string, form: StartRunForm): string {
  const body = startRunBody(form);
  const parts = ["agent-runner", "-p", slug, "start"];
  if (typeof body.provider === "string") parts.push("--provider", body.provider);
  for (const key of (body.tasks as string[] | undefined) ?? []) parts.push("-t", key);
  if (typeof body.milestone === "string") parts.push("--milestone", body.milestone);
  if (typeof body.max_tasks === "number") parts.push("--max-tasks", String(body.max_tasks));
  if (form.mode) parts.push("--run-mode", form.mode);
  if (form.isolate) parts.push("--isolate");
  return parts.join(" ");
}

export function StartRunButton({ slug, milestones }: { slug: string; milestones: { key: string; title: string }[] }) {
  const [open, setOpen] = useState(false);
  const [form, setForm] = useState<StartRunForm>({ provider: "", scope: "next", tasks: "", milestone: milestones[0]?.key ?? "", maxTasks: "", mode: "", isolate: false });
  const settings = useApi<{ run_providers: string[]; default_provider: string | null }>(open ? "/settings" : null);
  const action = useAction();
  const update = (change: Partial<StartRunForm>) => setForm((current) => ({ ...current, ...change }));
  const close = () => {
    setOpen(false);
    action.clear();
  };
  const submit = async (event: FormEvent) => {
    event.preventDefault();
    const result = await action.run("POST", `/projects/${encodeURIComponent(slug)}/runs`, startRunBody(form));
    if (result) close();
  };
  const fallback = settings.data?.default_provider;
  const incomplete = (form.scope === "tasks" && parseKeys(form.tasks).length === 0) || (form.scope === "milestone" && !form.milestone);
  return (
    <>
      <button type="button" className="button" onClick={() => setOpen(true)}>
        Start run
      </button>
      <Dialog title="Start a run" open={open} onClose={close}>
        <form className="form" onSubmit={(event) => void submit(event)}>
          <div className="field-row">
            <label className="field">
              <span>Agent</span>
              <select value={form.provider} onChange={(event) => update({ provider: event.target.value })}>
                <option value="">{fallback ? `Default (${titleCase(fallback)})` : "Project default"}</option>
                {(settings.data?.run_providers ?? []).map((name) => (
                  <option key={name} value={name}>
                    {titleCase(name)}
                  </option>
                ))}
              </select>
            </label>
            <label className="field">
              <span>Work on</span>
              <select value={form.scope} onChange={(event) => update({ scope: event.target.value as StartRunForm["scope"] })}>
                <option value="next">Next ready tasks</option>
                <option value="tasks">Specific tasks</option>
                {milestones.length > 0 ? <option value="milestone">A milestone</option> : null}
              </select>
            </label>
          </div>
          {form.scope === "tasks" ? (
            <label className="field">
              <span>Task keys</span>
              <input value={form.tasks} onChange={(event) => update({ tasks: event.target.value })} placeholder="For example HEL-1, HEL-2" autoFocus />
            </label>
          ) : null}
          {form.scope === "milestone" ? (
            <label className="field">
              <span>Milestone</span>
              <select value={form.milestone} onChange={(event) => update({ milestone: event.target.value })}>
                {milestones.map((milestone) => (
                  <option key={milestone.key} value={milestone.key}>
                    {milestone.key} {milestone.title}
                  </option>
                ))}
              </select>
            </label>
          ) : null}
          <label className="field">
            <span>Mode</span>
            <select value={form.mode} onChange={(event) => update({ mode: event.target.value as StartRunForm["mode"] })}>
              <option value="">Project default</option>
              <option value="native">Native: only the task, no added rules</option>
              <option value="task">Task: the task with checks and rules</option>
              <option value="managed">Managed: also require checks and review every change</option>
            </select>
          </label>
          <label className="field">
            <span>Stop after this many tasks (empty for the configured budget)</span>
            <input type="number" min={1} max={1000} value={form.maxTasks} onChange={(event) => update({ maxTasks: event.target.value })} />
          </label>
          <label className="check">
            <input type="checkbox" checked={form.isolate} onChange={(event) => update({ isolate: event.target.checked })} />
            <span>Work in a separate worktree and commit verified tasks to a branch, leaving your checkout untouched</span>
          </label>
          <Problem message={action.error} />
          <div className="form-actions">
            <button type="button" className="button quiet" onClick={close}>
              Cancel
            </button>
            <button type="submit" className="button" disabled={action.pending || incomplete}>
              {action.pending ? "Starting…" : "Start run"}
            </button>
          </div>
          <p className="note">
            The run continues in the background after you close the dashboard. From a terminal: <CliCommand command={startRunCommand(slug, form)} />
          </p>
        </form>
      </Dialog>
    </>
  );
}

function FormButtons({ pending, disabled, label, busy, onCancel }: { pending: boolean; disabled: boolean; label: string; busy: string; onCancel: () => void }) {
  return (
    <div className="form-actions">
      <button type="button" className="button quiet" onClick={onCancel}>
        Cancel
      </button>
      <button type="submit" className="button" disabled={pending || disabled}>
        {pending ? busy : label}
      </button>
    </div>
  );
}

export function AddProjectButton() {
  const [open, setOpen] = useState(false);
  const [path, setPath] = useState("");
  const [name, setName] = useState("");
  const action = useAction();
  const close = () => {
    setOpen(false);
    action.clear();
  };
  const submit = async (event: FormEvent) => {
    event.preventDefault();
    const result = await action.run<{ project: { slug: string } }>("POST", "/projects", { path: path.trim(), name: name.trim() || null });
    if (!result) return;
    setPath("");
    setName("");
    close();
    window.location.hash = href({ view: "project", slug: result.project.slug, tab: "overview" });
  };
  return (
    <>
      <button type="button" className="button" onClick={() => setOpen(true)}>
        Add project
      </button>
      <Dialog title="Add a project" open={open} onClose={close}>
        <form className="form" onSubmit={(event) => void submit(event)}>
          <label className="field">
            <span>Folder</span>
            <input value={path} onChange={(event) => setPath(event.target.value)} placeholder="The project's full path" required autoFocus />
          </label>
          <label className="field">
            <span>Name (optional)</span>
            <input value={name} onChange={(event) => setName(event.target.value)} />
          </label>
          <p className="note">Agent Runner reads the folder to detect its stack and index its documentation. Nothing is written into it.</p>
          <Problem message={action.error} />
          <FormButtons pending={action.pending} disabled={path.trim() === ""} label="Add project" busy="Adding…" onCancel={close} />
          <p className="note">
            From a terminal: <CliCommand command="agent-runner project add <path>" />, or <CliCommand command="agent-runner workspace add <path>" /> for a folder of projects.
          </p>
        </form>
      </Dialog>
    </>
  );
}

export function RestoreProjectButton({ slug }: { slug: string }) {
  const action = useAction();
  return (
    <span className="confirm">
      <button type="button" className="button" disabled={action.pending} onClick={() => void action.run("POST", `/projects/${encodeURIComponent(slug)}/restore`, {})}>
        Restore
      </button>
      <Problem message={action.error} />
    </span>
  );
}

/** Archiving keeps everything; removal deletes Agent Runner's records after the slug is typed. */
function ProjectLifecycle({ slug, root, onDone }: { slug: string; root: string; onDone: () => void }) {
  const [removing, setRemoving] = useState(false);
  const [confirm, setConfirm] = useState("");
  const action = useAction();
  const path = `/projects/${encodeURIComponent(slug)}`;
  const archive = async () => {
    if (await action.run("POST", `${path}/archive`, {})) onDone();
  };
  const remove = async (event: FormEvent) => {
    event.preventDefault();
    if (await action.run("POST", `${path}/remove`, { confirm })) {
      onDone();
      window.location.hash = href({ view: "projects" });
    }
  };
  return (
    <div className="lifecycle">
      <h3>Archive or remove</h3>
      <p className="note">Archiving hides the project and stops it from starting runs. Its tasks and history are kept, and you can restore it from the projects page.</p>
      {removing ? (
        <form className="form" onSubmit={(event) => void remove(event)}>
          <label className="field">
            <span>
              Removing deletes this project's tasks, milestones, memory and session history from Agent Runner. Files in {root} are not touched. Type <code>{slug}</code> to confirm.
            </span>
            <input value={confirm} onChange={(event) => setConfirm(event.target.value)} autoFocus />
          </label>
          <Problem message={action.error} />
          <div className="form-actions">
            <button type="button" className="button quiet" onClick={() => setRemoving(false)}>
              Keep project
            </button>
            <button type="submit" className="button danger" disabled={action.pending || confirm.trim() !== slug}>
              Remove project
            </button>
          </div>
        </form>
      ) : (
        <>
          <Problem message={action.error} />
          <div className="form-actions">
            <button type="button" className="button quiet" disabled={action.pending} onClick={() => void archive()}>
              Archive project
            </button>
            <button type="button" className="button quiet" onClick={() => setRemoving(true)}>
              Remove…
            </button>
          </div>
        </>
      )}
    </div>
  );
}

export function EditProjectButton({ slug, name, description, root }: { slug: string; name: string; description: string | null; root: string }) {
  const [open, setOpen] = useState(false);
  const [title, setTitle] = useState(name);
  const [text, setText] = useState(description ?? "");
  const action = useAction();
  const show = () => {
    setTitle(name);
    setText(description ?? "");
    setOpen(true);
  };
  const close = () => {
    setOpen(false);
    action.clear();
  };
  const submit = async (event: FormEvent) => {
    event.preventDefault();
    if (await action.run("PATCH", `/projects/${encodeURIComponent(slug)}`, { name: title, description: text })) close();
  };
  return (
    <>
      <button type="button" className="button quiet" onClick={show}>
        Edit details
      </button>
      <Dialog title="Project details" open={open} onClose={close}>
        <form className="form" onSubmit={(event) => void submit(event)}>
          <label className="field">
            <span>Name</span>
            <input value={title} onChange={(event) => setTitle(event.target.value)} required autoFocus />
          </label>
          <label className="field">
            <span>Description</span>
            <textarea rows={3} value={text} onChange={(event) => setText(event.target.value)} />
          </label>
          <Problem message={action.error} />
          <FormButtons pending={action.pending} disabled={title.trim() === ""} label="Save" busy="Saving…" onCancel={close} />
          <p className="note">
            From a terminal: <CliCommand command={`agent-runner -p ${slug} project set --name "<name>" --description "<text>"`} />
          </p>
        </form>
        {open ? <ProjectLifecycle slug={slug} root={root} onDone={close} /> : null}
      </Dialog>
    </>
  );
}

export function MilestoneButton({ slug, milestone }: { slug: string; milestone?: { key: string; title: string; description: string | null } }) {
  const [open, setOpen] = useState(false);
  const [title, setTitle] = useState("");
  const [description, setDescription] = useState("");
  const [key, setKey] = useState("");
  const action = useAction();
  const show = () => {
    setTitle(milestone?.title ?? "");
    setDescription(milestone?.description ?? "");
    setKey("");
    setOpen(true);
  };
  const close = () => {
    setOpen(false);
    action.clear();
  };
  const submit = async (event: FormEvent) => {
    event.preventDefault();
    const base = `/projects/${encodeURIComponent(slug)}/milestones`;
    const done = milestone
      ? await action.run("PATCH", `${base}/${encodeURIComponent(milestone.key)}`, { title, description })
      : await action.run("POST", base, { title, description: description.trim() || null, key: key.trim() || null });
    if (done) close();
  };
  const command = milestone
    ? `agent-runner -p ${slug} milestone edit ${milestone.key} --title "<title>"`
    : `agent-runner -p ${slug} milestone add "<title>"`;
  return (
    <>
      {milestone ? (
        <button type="button" className="link" onClick={show} aria-label={`Edit ${milestone.title}`}>
          Edit
        </button>
      ) : (
        <button type="button" className="button" onClick={show}>
          New milestone
        </button>
      )}
      <Dialog title={milestone ? `Edit ${milestone.key}` : "New milestone"} open={open} onClose={close}>
        <form className="form" onSubmit={(event) => void submit(event)}>
          <label className="field">
            <span>Title</span>
            <input value={title} onChange={(event) => setTitle(event.target.value)} required autoFocus />
          </label>
          <label className="field">
            <span>Description</span>
            <textarea rows={3} value={description} onChange={(event) => setDescription(event.target.value)} />
          </label>
          {milestone ? null : (
            <label className="field">
              <span>Key (optional)</span>
              <input value={key} onChange={(event) => setKey(event.target.value)} placeholder="For example M3 or PHASE-2" />
            </label>
          )}
          <Problem message={action.error} />
          <FormButtons pending={action.pending} disabled={title.trim() === ""} label={milestone ? "Save" : "Create milestone"} busy="Saving…" onCancel={close} />
          <p className="note">
            Tasks join a milestone from their edit dialog. From a terminal: <CliCommand command={command} />
          </p>
        </form>
      </Dialog>
    </>
  );
}

export function runSentence(run: ActiveRun): string {
  if (run.stop_requested) return "Stopping after the current session";
  if (run.pause_requested && run.status !== "paused") return "Pausing after the current task";
  if (run.status === "waiting") return run.resume_at ? `Waiting until ${new Date(run.resume_at).toLocaleTimeString()}${run.wait_reason ? ` · ${run.wait_reason}` : ""}` : (run.wait_reason ?? "Waiting");
  if (run.status === "running") return `Running since ${relative(run.started_at)}`;
  return titleCase(run.status);
}

const RESUMABLE = ["paused", "waiting", "interrupted", "queued"];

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
          {runSentence(run)} · {titleCase(run.mode)} mode · {run.tasks_completed} done
        </span>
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
          {RESUMABLE.includes(run.status) ? (
            <button type="button" className="button" disabled={action.pending} onClick={() => void action.run("POST", `/runs/${run.id}/resume`, {})}>
              Resume
            </button>
          ) : null}
          {(run.status === "running" || run.status === "waiting") && !run.pause_requested ? (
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
