import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import test from "node:test";
import { jobRunning } from "./ci-web-jobs.mjs";

const read = (path) => readFileSync(new URL(path, import.meta.url), "utf8");

test("Web CI runs the Activity accessibility matrix through the Usage browser suite", () => {
  const workflow = read("../workflows/ci-web.yml");
  const name = "Usage browser layouts and states";
  const job = jobRunning(workflow, name);
  const step = job.split(`name: "${name}"`)[1].split("\n      -")[0];
  assert.match(step, /run: "npx playwright test --config e2e\/usage\.config\.ts"/);
  assert.doesNotMatch(step, /\bif:|continue-on-error/);
  const config = read("../../web/e2e/usage.config.ts");
  const suite = config.match(/testMatch: \[([\s\S]*?)\],/)?.[1];
  assert.match(suite ?? "", /'operations-activity-sandbox-a11y\.check\.ts'/);
  assert.ok(workflow.includes("../.github/scripts/operations-activity-ci.test.mjs"));
});
