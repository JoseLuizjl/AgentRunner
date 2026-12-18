import { describe, expect, it } from "vitest";

import { parseKeys, parseLines, runSentence, startRunBody, startRunCommand, statusActions } from "./actions";
import type { ActiveRun, TaskRow } from "./api";
import { compactNumber, projectsSentence, relative } from "./format";
import { href, parseRoute } from "./hooks";
import { parseBlocks, safeHref } from "./markdown";
import { eventState, phaseName, verificationLabel } from "./views/Overview";
import { differenceText, loadingLabel, pointerSummary } from "./views/Knowledge";
import { pendingDependencies, roadmapLede, taskDetail } from "./views/Roadmap";
import { cardDetail, groupOf, matches, sortTasks } from "./views/Tasks";

const task = (overrides: Partial<TaskRow>): TaskRow => ({
  key: "AR-1",
  title: "Wire the parser",
  status: "pending",
  readiness: "ready",
  priority: "medium",
  kind: "task",
  labels: ["backend"],
  attempts: 0,
  max_attempts: 3,
  blocked_reason: null,
  completion_source: null,
  depends_on: [],
  blocks: 0,
  milestone_id: null,
  updated_at: "2026-11-30T10:00:00Z",
  completed_at: null,
  ...overrides,
});

describe("routing", () => {
  it("round-trips project routes including nested document paths", () => {
    const route = { view: "project" as const, slug: "demo", tab: "knowledge" as const, item: "docs/guide one.md" };
    expect(parseRoute(href(route))).toEqual(route);
    expect(parseRoute("#/p/demo/unknown")).toEqual({ view: "project", slug: "demo", tab: "overview", item: undefined });
    expect(parseRoute("")).toEqual({ view: "projects" });
  });
});

describe("markdown", () => {
  it("parses structure without interpreting HTML", () => {
    const blocks = parseBlocks("# Title\n\nSome <script>alert(1)</script> text\n\n- one\n- two\n\n```\ncode\n```");
    expect(blocks.map((b) => b.type)).toEqual(["heading", "paragraph", "list", "code"]);
    expect(blocks[1]).toEqual({ type: "paragraph", text: "Some <script>alert(1)</script> text" });
  });

  it("only allows http and https links", () => {
    expect(safeHref("https://example.com/a")).toBe("https://example.com/a");
    expect(safeHref("javascript:alert(1)")).toBeNull();
    expect(safeHref("data:text/html,hi")).toBeNull();
    expect(safeHref("relative/path")).toBeNull();
  });
});

describe("tasks", () => {
  it("groups tasks the way the list shows them", () => {
    expect(groupOf(task({ status: "blocked" }))).toBe("blocked");
    expect(groupOf(task({ readiness: "blocked_by_dependency" }))).toBe("blocked");
    expect(groupOf(task({ status: "retrying" }))).toBe("progress");
    expect(groupOf(task({ status: "completed" }))).toBe("done");
    expect(groupOf(task({}))).toBe("todo");
  });

  it("filters by free text and field prefixes", () => {
    const row = task({});
    expect(matches(row, "parser")).toBe(true);
    expect(matches(row, "label:back")).toBe(true);
    expect(matches(row, "status:blocked")).toBe(false);
    expect(matches(row, "priority:me parser")).toBe(true);
    expect(matches(task({ milestone: { key: "m1", title: "Phase 0 — Audit" } }), "phase:audit")).toBe(true);
    expect(matches(row, "milestone:audit")).toBe(false);
  });

  it("sorts by priority, then by key number rather than text", () => {
    const rows = [task({ key: "HEL-10", priority: "low" }), task({ key: "HEL-9", priority: "low" }), task({ key: "HEL-2", priority: "critical" })];
    expect(sortTasks(rows, "priority").map((t) => t.key)).toEqual(["HEL-2", "HEL-9", "HEL-10"]);
    expect(sortTasks(rows, "key").map((t) => t.key)).toEqual(["HEL-2", "HEL-9", "HEL-10"]);
  });

  it("puts blocker details under the title instead of beside it", () => {
    expect(taskDetail(task({ status: "blocked", blocked_reason: "gh is not authenticated" }))).toBe("Blocked · gh is not authenticated");
    expect(taskDetail(task({ readiness: "waiting_on_dependencies", depends_on: ["HEL-1"] }))).toBe("Waiting for HEL-1");
    expect(taskDetail(task({}))).toBe("Ready");
    expect(cardDetail(task({ status: "blocked", blocks: 2, blocked_reason: "No network" }))).toBe("No network");
    expect(cardDetail(task({ priority: "high" }))).toBe("Ready");
  });
});

describe("formatting", () => {
  it("strips redundant phase prefixes and section references", () => {
    expect(phaseName("Phase 3 — Organizer (§9, §10)")).toBe("Organizer");
    expect(phaseName("Phase 2: Payments")).toBe("Payments");
    expect(phaseName("Release 1.0")).toBe("Release 1.0");
  });

  it("summarizes project states in plain language", () => {
    expect(projectsSentence(["needs_you", "needs_you", "waiting"])).toBe("Two need you, one is waiting.");
    expect(projectsSentence(["quiet"])).toBe("1 project, all quiet.");
    expect(projectsSentence([])).toBe("No projects registered yet.");
  });

  it("formats numbers and relative times", () => {
    expect(compactNumber(9_800_000)).toBe("9.8M");
    expect(compactNumber(1_500)).toBe("1.5k");
    const now = new Date("2026-11-30T12:00:00Z");
    expect(relative("2026-11-30T11:50:00Z", now)).toBe("10 min ago");
    expect(relative("2026-11-30T11:59:30Z", now)).toBe("just now");
  });
});

describe("overview facts", () => {
  const base = { gates: 2, gates_trusted: true, checks: 0, failing_checks: 0 };

  it("describes verification from configuration and history", () => {
    expect(verificationLabel({ ...base, gates: 0 })).toBe("None configured");
    expect(verificationLabel({ ...base, gates_trusted: false })).toBe("Not approved");
    expect(verificationLabel(base)).toBe("2 gates, not run yet");
    expect(verificationLabel({ ...base, checks: 2, failing_checks: 1 })).toBe("1 failing");
    expect(verificationLabel({ ...base, checks: 2 })).toBe("Passing");
  });

  it("maps events to states", () => {
    expect(eventState("task.completed")).toBe("completed");
    expect(eventState("task.blocked")).toBe("failed");
    expect(eventState("task.continued")).toBe("waiting");
  });
});

describe("dashboard actions", () => {
  it("offers only status changes that don't race with an agent", () => {
    expect(statusActions("running", false)).toEqual([]);
    expect(statusActions("pending", true)).toEqual([]);
    expect(statusActions("pending", false)).toEqual(["block", "cancel"]);
    expect(statusActions("blocked", false)).toEqual(["reopen", "cancel"]);
    expect(statusActions("completed", false)).toEqual(["reopen"]);
  });

  it("parses form lists", () => {
    expect(parseLines("one\n\n two \r\nthree")).toEqual(["one", "two", "three"]);
    expect(parseKeys("hel-3, HEL-4  hel-5")).toEqual(["HEL-3", "HEL-4", "HEL-5"]);
  });

  it("describes runs in plain words", () => {
    const run: ActiveRun = { id: "r", status: "running", provider: "codex", workflow: "run", mode: "task", target_branch: null, tasks_completed: 0, wait_reason: null, resume_at: null, stop_requested: false, pause_requested: false, started_at: new Date().toISOString() };
    expect(runSentence({ ...run, stop_requested: true })).toBe("Stopping after the current session");
    expect(runSentence({ ...run, status: "waiting", wait_reason: "usage limit" })).toBe("usage limit");
    expect(runSentence({ ...run, status: "paused" })).toBe("Paused");
    expect(runSentence({ ...run, status: "paused", pause_requested: true })).toBe("Paused");
  });
});

describe("agent instructions", () => {
  const file = { path: "AGENTS.md", size_bytes: 10, loading: "at_start" as const, reason: "Read at start", same_as: null, pointed_to: false };
  it("labels how a provider loads each file", () => {
    expect(loadingLabel("in_directory")).toBe("Read in its directory");
    expect(loadingLabel("undocumented")).toBe("Undocumented");
  });
  it("explains why Agent Runner adds nothing", () => {
    const report = { provider: "codex", context: "standard" as const, files: [file], skills: [], contributing: [], differences: [], user_files: [], prompt_pointer: null };
    expect(pointerSummary(report)).toContain("reads every instruction file");
    expect(pointerSummary({ ...report, files: [] })).toContain("no instruction files");
    expect(pointerSummary({ ...report, context: "minimal" })).toContain("minimal");
    expect(pointerSummary({ ...report, prompt_pointer: "Read CLAUDE.md" })).toBe("Read CLAUDE.md");
  });
});

describe("starting runs", () => {
  const base = { provider: "", scope: "next" as const, tasks: "", milestone: "M1", maxTasks: "", mode: "" as const, isolate: false };

  it("sends only what was chosen", () => {
    expect(startRunBody(base)).toEqual({ isolate: false });
    expect(startRunBody({ ...base, provider: "codex", scope: "tasks", tasks: "hel-1, HEL-2", maxTasks: "2", isolate: true })).toEqual({
      provider: "codex",
      tasks: ["HEL-1", "HEL-2"],
      max_tasks: 2,
      isolate: true,
    });
    expect(startRunBody({ ...base, scope: "milestone", maxTasks: "0" })).toEqual({ milestone: "M1", isolate: false });
  });

  it("shows the matching terminal command", () => {
    expect(startRunCommand("helix", { ...base, provider: "codex", scope: "tasks", tasks: "HEL-1", maxTasks: "1", isolate: true })).toBe(
      "agent-runner -p helix start --provider codex -t HEL-1 --max-tasks 1 --isolate",
    );
    expect(startRunBody({ ...base, mode: "managed" })).toEqual({ mode: "managed", isolate: false });
    expect(startRunCommand("helix", { ...base, mode: "native" })).toBe("agent-runner -p helix start --run-mode native");
  });
});

describe("roadmap summary", () => {
  const done = { status: "completed" };
  it("doesn't call empty phases complete", () => {
    expect(roadmapLede([])).toBe("Phases and features for this project.");
    expect(roadmapLede([{ title: "Orders", tasks: [] }])).toBe("No tasks are in a phase yet.");
    expect(roadmapLede([{ title: "Orders", tasks: [done] }, { title: "Payments", tasks: [] }])).toBe("Every phase with tasks is complete.");
    expect(roadmapLede([{ title: "Orders", tasks: [done] }])).toBe("Every phase is complete.");
    expect(roadmapLede([{ title: "Orders", tasks: [done, { status: "ready" }] }])).toBe("Now working through Orders.");
  });
});

describe("instruction differences", () => {
  it("names the folder, or the root", () => {
    expect(differenceText({ directory: "", files: ["AGENTS.md", "CLAUDE.md"] })).toBe("AGENTS.md and CLAUDE.md differ in the project root, so Codex and Claude Code get different instructions there.");
    expect(differenceText({ directory: "web", files: ["web/AGENTS.md", "web/.claude/CLAUDE.md"] })).toContain("differ in web/,");
  });
});

it("ranks direct dependencies across phases and ignores closed tasks", () => {
  const a = task({ key: "A" });
  const b = task({ key: "B", depends_on: ["A", "A"], milestone_id: 2 });
  const c = task({ key: "C", depends_on: ["A", "B", "D", "missing"] });
  const d = task({ key: "D", status: "completed" });
  const e = task({ key: "E", status: "cancelled", depends_on: ["B"] });
  expect(pendingDependencies([c, b, a, d, e])).toEqual([[a, [c, b]], [b, [c]]]);
  expect(pendingDependencies([a, d, e])).toEqual([]);
});
