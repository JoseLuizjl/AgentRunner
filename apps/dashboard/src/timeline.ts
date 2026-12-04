import type { SessionEvent } from "./api";
import { titleCase } from "./format";

export type TimelineEntry =
  | { type: "message"; id: number; at: string; text: string }
  | { type: "command"; id: number; at: string; command: string; exitCode: number | null; output: string | null; failed: boolean; recorded: boolean }
  | { type: "tool"; id: number; at: string; text: string }
  | { type: "file"; id: number; at: string; path: string }
  | { type: "notice"; id: number; at: string; label: string; text: string; alert: boolean };

const noticeLabels: Record<string, string> = {
  "agent.session": "Session",
  "agent.error": "Error",
  "agent.rate_limit": "Limit",
};

function field<T>(payload: SessionEvent["payload"], key: string, check: (value: unknown) => value is T): T | null {
  const value = payload && typeof payload === "object" ? (payload as Record<string, unknown>)[key] : undefined;
  return check(value) ? value : null;
}

function has(payload: SessionEvent["payload"], key: string): boolean {
  return payload !== null && typeof payload === "object" && key in payload;
}

const isNumber = (value: unknown): value is number => typeof value === "number";
const isString = (value: unknown): value is string => typeof value === "string";
const isBoolean = (value: unknown): value is boolean => typeof value === "boolean";

/**
 * Turns stored session events into what the session page shows. Claude Code reports a command's
 * output in a later event; it is attached to the earliest command with the same text that has no
 * output yet, so the pair reads as one step. Commands stored before output was recorded have no
 * `output` key at all, which `recorded` keeps apart from a provider that reports none.
 */
export function buildTimeline(events: SessionEvent[]): TimelineEntry[] {
  const entries: TimelineEntry[] = [];
  for (const event of events) {
    const at = event.created_at;
    switch (event.kind) {
      case "agent.message":
        entries.push({ type: "message", id: event.id, at, text: event.message });
        break;
      case "agent.command": {
        const exitCode = field(event.payload, "exit_code", isNumber);
        entries.push({
          type: "command",
          id: event.id,
          at,
          command: event.message,
          exitCode,
          output: field(event.payload, "output", isString),
          failed: exitCode !== null && exitCode !== 0,
          recorded: has(event.payload, "output"),
        });
        break;
      }
      case "agent.command_output": {
        const output = field(event.payload, "output", isString) ?? "";
        const failed = field(event.payload, "failed", isBoolean) ?? false;
        const waiting = entries.find((entry) => entry.type === "command" && entry.command === event.message && entry.output === null);
        if (waiting && waiting.type === "command") {
          waiting.output = output;
          waiting.failed = waiting.failed || failed;
        } else {
          entries.push({ type: "command", id: event.id, at, command: event.message, exitCode: null, output, failed, recorded: true });
        }
        break;
      }
      case "agent.tool":
        entries.push({ type: "tool", id: event.id, at, text: event.message });
        break;
      case "agent.file_changed":
        entries.push({ type: "file", id: event.id, at, path: event.message });
        break;
      default:
        entries.push({
          type: "notice",
          id: event.id,
          at,
          label: noticeLabels[event.kind] ?? titleCase(event.kind.replace(/^(agent|session|task|run)\./, "").replace(/_/g, " ")),
          text: event.message,
          alert: event.kind === "agent.error" || event.kind === "agent.rate_limit",
        });
    }
  }
  return entries;
}

export function lineCount(text: string): number {
  return text === "" ? 0 : text.split("\n").length;
}
