import { mkdirSync } from "node:fs";
import { join } from "node:path";

import { chromium } from "playwright-core";

const [url, outDir = "smoke-output", ...routes] = process.argv.slice(2);
if (!url) {
  console.error("usage: node scripts/smoke.mjs <dashboard-url-with-token> [output-dir] [route ...]");
  process.exit(2);
}

const channel = process.env.PLAYWRIGHT_CHANNEL ?? (process.platform === "win32" ? "msedge" : "chrome");
const targets = routes.length > 0 ? routes : ["projects", "activity", "sessions", "settings"];
const width = Number(process.env.SMOKE_WIDTH ?? 1440);
const height = Number(process.env.SMOKE_HEIGHT ?? 900);
mkdirSync(outDir, { recursive: true });

const browser = await chromium.launch({ channel, headless: true });
const failures = [];
for (const scheme of ["light", "dark"]) {
  const context = await browser.newContext({ viewport: { width, height }, colorScheme: scheme });
  const page = await context.newPage();
  page.on("pageerror", (error) => failures.push(`${scheme}: page error ${error.message}`));
  page.on("console", (message) => {
    if (message.type() === "error") failures.push(`${scheme}: console ${message.text()}`);
  });
  await page.goto(url, { waitUntil: "domcontentloaded" });
  for (const route of targets) {
    await page.evaluate((hash) => {
      window.location.hash = hash;
    }, `#/${route}`);
    await page.waitForSelector("main h1", { timeout: 10_000 });
    await page.waitForFunction(() => !document.querySelector("[aria-busy='true']"), undefined, { timeout: 10_000 });
    const file = join(outDir, `${width}-${scheme}-${route.replaceAll("/", "-")}.png`);
    await page.screenshot({ path: file });
    console.log(`captured ${file}`);
  }
  await context.close();
}
await browser.close();
if (failures.length > 0) {
  console.error(failures.join("\n"));
  process.exit(1);
}
