import { expect, test } from "vitest";
import { usageByModel } from "./usage";

test("keeps partial coverage, zero prices and active sessions distinct", () => {
  const usage = { input_tokens: 10, output_tokens: 4, cache_read_tokens: null, cache_write_tokens: null, cost_usd: 0, source: "provider" };
  const sample = { provider: "cli", model: "a", status: "succeeded", usage };
  const rows = usageByModel([sample, { ...sample, status: "running", usage: { ...usage, cost_usd: null, input_tokens: null } }, { ...sample, model: null }, { ...sample, provider: "other" }]);
  expect(rows).toHaveLength(3);
  expect(rows[0]).toMatchObject({ count: 2, finished: 1, succeeded: 1, priced: 1, cost: 0, measured: 1, input: 10, output: 4 });
});
