import assert from "node:assert/strict";
import { createRequire } from "node:module";
import { readFileSync } from "node:fs";
import { fileURLToPath } from "node:url";
import test from "node:test";
import { browserConfigs } from "../../web/scripts/ui-contracts/inventory.mjs";
import { browserReport } from "../../web/scripts/ui-contracts/run-browser.mjs";
import { verifyBrowserReport } from "../../web/scripts/ui-contracts/browser-report.mjs";
import { jobWith } from "./ci-web-jobs.mjs";

const require = createRequire(
  new URL("../../web/package.json", import.meta.url),
);
const yaml = require("js-yaml");
const root = fileURLToPath(new URL("../../web/", import.meta.url));
const workflow = readFileSync(
  new URL("../workflows/ci-web-journeys.yml", import.meta.url),
  "utf8",
);
const checks = "node --test ../.github/scripts/ui-contract-inventory.test.mjs";
const fetchBase =
  'git fetch --no-tags --depth=1 origin "$CMA_UI_CONTRACT_BASE"';
const runner = "node scripts/ui-contracts/run-browser.mjs run";

function verifyWorkflow(source, configs = browserConfigs()) {
  const parsed = yaml.load(source);
  const job = jobWith(
    parsed,
    (step) => step.run === checks,
    "UI contract inventory integrity",
  );
  const integrityIndex = job.steps.findIndex((step) => step.run === checks);
  const integrity = job.steps[integrityIndex];
  const fetch = job.steps[integrityIndex - 1];
  assert.equal(
    integrity.env?.CMA_UI_CONTRACT_BASE,
    "${{ github.event.pull_request.base.sha }}",
  );
  assert.equal(fetch?.run, fetchBase);
  assert.equal(fetch.if, "github.event.pull_request.base.sha != ''");
  assert.equal(
    fetch.env?.CMA_UI_CONTRACT_BASE,
    integrity.env.CMA_UI_CONTRACT_BASE,
  );
  assert.equal(fetch["continue-on-error"], undefined);
  for (const location of [job, integrity]) {
    assert.equal(location.if, undefined);
    assert.equal(location["continue-on-error"], undefined);
  }
  for (const config of configs) {
    const command = `${runner} ${config}`;
    const matches = job.steps.filter((step) => step.run === command);
    assert.equal(
      matches.length,
      1,
      `Execute the registered suite exactly once: ${config}`,
    );
    const [step] = matches;
    assert.equal(step.if, undefined);
    assert.equal(step["continue-on-error"], undefined);
    assert.ok(
      step["timeout-minutes"] > 0,
      `Give ${config} an independent deadline`,
    );
    for (const variable of ["PLAYWRIGHT_JSON_OUTPUT_FILE", "CMA_E2E_BROWSERS"])
      assert.equal(step.env?.[variable], undefined);
  }
}

test("Web CI executes each registered config and its inventory check", () => {
  verifyWorkflow(workflow);
  for (const config of browserConfigs()) {
    const { report, status } = browserReport(config, false);
    assert.equal(status, 0);
    verifyBrowserReport(report, { root, config });
    if (config === "e2e/ui-primitives.config.ts") {
      assert.equal(report.config.workers, 2);
      assert.equal(report.config.fullyParallel, true);
    }
  }
});

test("rejects a removed or filtered workflow run and permissive failure", () => {
  for (const config of browserConfigs()) {
    const command = `${runner} ${config}`;
    for (const replacement of [
      "true",
      `${command} --grep subset`,
      `true"\n        continue-on-error: true\n        run: "${command}`,
    ])
      assert.throws(() =>
        verifyWorkflow(workflow.replace(command, replacement)),
      );
  }
  assert.throws(() => verifyWorkflow(workflow.replace(checks, "true")));
  assert.throws(() => verifyWorkflow(workflow.replace(fetchBase, "true")));
  assert.throws(() =>
    verifyWorkflow(
      workflow.replace("github.event.pull_request.base.sha != ''", "''"),
    ),
  );
});
