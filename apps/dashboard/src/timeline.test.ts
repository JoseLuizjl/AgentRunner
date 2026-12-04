import { describe, expect, it } from "vitest";

import type { SessionEvent } from "./api";
import { buildTimeline, lineCount } from "./timeline";

let next = 0;
const event = (kind: string, message: string, payload: unknown = null): SessionEvent => {
  next += 1;
  return { id: next, kind, message, created_at: "2026-12-04T12:00:00Z", payload };
};

describe("session timeline", () => {
  it("attaches later command output to the command that produced it", () => {
    const entries = buildTimeline([
      event("agent.command", "cargo test"),
      event("agent.message", "Running the tests"),
      event("agent.command_output", "cargo test", { output: "1 failed", failed: true }),
    ]);
    expect(entries).toHaveLength(2);
    expect(entries[0]).toMatchObject({ type: "command", command: "cargo test", output: "1 failed", failed: true, exitCode: null });
  });

  it("pairs repeated commands in order", () => {
    const entries = buildTimeline([
      event("agent.command", "npm test"),
      event("agent.command", "npm test"),
      event("agent.command_output", "npm test", { output: "first", failed: false }),
    ]);
    expect(entries.map((entry) => entry.type === "command" && entry.output)).toEqual(["first", null]);
  });

  it("keeps exit codes reported with the command and treats non-zero as failed", () => {
    const [ok, bad] = buildTimeline([
      event("agent.command", "git status", { exit_code: 0, output: "clean" }),
      event("agent.command", "cargo build", { exit_code: 101, output: null }),
    ]);
    expect(ok).toMatchObject({ exitCode: 0, failed: false, output: "clean" });
    expect(bad).toMatchObject({ exitCode: 101, failed: true, output: null });
  });

  it("reads events stored before outputs were recorded", () => {
    const [old, current] = buildTimeline([
      event("agent.command", "ls", { kind: "command_executed", command: "ls", exit_code: null }),
      event("agent.command", "ls", { exit_code: null, output: null }),
    ]);
    expect(old).toMatchObject({ type: "command", exitCode: null, output: null, failed: false, recorded: false });
    expect(current).toMatchObject({ recorded: true });
  });

  it("marks errors and limits, and labels other events", () => {
    const entries = buildTimeline([
      event("agent.error", "stream closed"),
      event("agent.rate_limit", "five_hour limit rejected"),
      event("session.ended", "Session ended"),
      event("agent.file_changed", "src/lib.rs"),
    ]);
    expect(entries.map((entry) => entry.type === "notice" && [entry.label, entry.alert])).toEqual([
      ["Error", true],
      ["Limit", true],
      ["Ended", false],
      false,
    ]);
    expect(entries[3]).toMatchObject({ type: "file", path: "src/lib.rs" });
  });

  it("counts output lines", () => {
    expect(lineCount("")).toBe(0);
    expect(lineCount("a\nb")).toBe(2);
  });
});
