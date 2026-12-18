import type { Session } from "./api";

type Sample = Pick<Session, "provider" | "model" | "status" | "usage">;

export function usageByModel(sessions: Sample[]) {
  const rows = new Map<string, { provider: string; model: string | null; count: number; finished: number; succeeded: number; cost: number; priced: number; input: number; output: number; measured: number }>();
  for (const { provider, model, status, usage } of sessions) {
    const key = JSON.stringify([provider, model]);
    const row = rows.get(key) ?? { provider, model, count: 0, finished: 0, succeeded: 0, cost: 0, priced: 0, input: 0, output: 0, measured: 0 };
    row.count++;
    if (status !== "running") row.finished++;
    if (status === "succeeded") row.succeeded++;
    if (usage.cost_usd != null) {
      row.cost += usage.cost_usd;
      row.priced++;
    }
    if (usage.input_tokens != null && usage.output_tokens != null) {
      row.input += usage.input_tokens;
      row.output += usage.output_tokens;
      row.measured++;
    }
    rows.set(key, row);
  }
  return [...rows.values()].sort((a, b) => b.count - a.count);
}
