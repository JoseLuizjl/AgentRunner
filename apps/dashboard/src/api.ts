export type ProjectStatus = "needs_you" | "working" | "waiting" | "paused" | "quiet" | "missing";

export interface ProjectSummary {
  slug: string;
  key: string;
  name: string;
  description: string | null;
  stack: string[];
  mode: string;
  level: string;
  state: string;
  root: string;
  status: ProjectStatus;
  sentence: string;
  progress: { done: number; total: number; unit: "tasks" | "features" };
  tasks: { total: number; completed: number; open: number; running: number; blocked: number; failed: number };
  last_activity: string | null;
}

export interface Overview {
  projects: ProjectSummary[];
  active_sessions: number;
}

export interface TaskRow {
  key: string;
  title: string;
  status: string;
  readiness: string;
  priority: string;
  kind: string;
  labels: string[];
  attempts: number;
  max_attempts: number;
  blocked_reason: string | null;
  blocker_kind?: string | null;
  completion_source: string | null;
  depends_on: string[];
  blocks: number;
  milestone_id: number | null;
  milestone?: { key: string; title: string };
  updated_at: string;
  completed_at: string | null;
  session?: { provider: string; started_at: string };
}

export interface ProjectDetails {
  summary: ProjectSummary;
  phases: { key: string; title: string; done: number; total: number }[];
  features: { total: number; verified: number };
  blocked: { key: string; title: string; status: string; reason: string | null; holds: number }[];
  working: { key: string; title: string; status: string; attempt: number; provider: string | null; started_at: string | null }[];
  next: TaskRow[];
  recently: { kind: string; message: string; at: string }[];
  about: { gates: number; gates_trusted: boolean; checks: number; failing_checks: number; repositories: number; documents: number; usage: UsageTotals; sessions: number };
}

export interface Session {
  id: string;
  project: string | null;
  provider: string;
  model: string | null;
  origin: string;
  objective: string | null;
  status: string;
  exit_reason: string | null;
  attempt: number;
  started_at: string;
  ended_at: string | null;
  usage: { input_tokens: number | null; output_tokens: number | null; cache_read_tokens: number | null; cache_write_tokens: number | null; cost_usd: number | null; source: string };
  files_changed: string[];
  summary: string | null;
}

export interface SessionEvent {
  id: number;
  kind: string;
  message: string;
  created_at: string;
  payload: unknown;
}

export interface ActivityEvent {
  id: number;
  kind: string;
  message: string;
  at: string;
  project: string | null;
}

export class ApiError extends Error {
  constructor(public status: number, message: string) {
    super(message);
  }
}

export async function api<T>(path: string): Promise<T> {
  let response: Response;
  try {
    response = await fetch(`/api/v1${path}`, { credentials: "same-origin", headers: { Accept: "application/json" } });
  } catch {
    throw new ApiError(0, "Agent Runner is not responding.");
  }
  if (!response.ok) {
    let message = response.statusText;
    try {
      const body = (await response.json()) as { error?: string };
      message = body.error ?? message;
    } catch {
      message = response.statusText;
    }
    throw new ApiError(response.status, message);
  }
  return (await response.json()) as T;
}

export interface UsageTotals {
  sessions_reported: number;
  input_tokens: number;
  output_tokens: number;
  cache_read_tokens: number;
  cache_write_tokens: number;
}
