import assert from "node:assert/strict";
import { createRequire } from "node:module";
import { readFileSync } from "node:fs";
import { fileURLToPath } from "node:url";
import test from "node:test";
import { browserConfigs, browserCoordinates } from "../../web/scripts/ui-contracts/inventory.mjs";
import { browserPart, browserReport } from "../../web/scripts/ui-contracts/run-browser.mjs";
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
const required = readFileSync(
  new URL("../workflows/ci-web-required.yml", import.meta.url),
  "utf8",
);
// web-ci-workflow-contract.rb pins the job that runs this suite for every Web change.
const requiredConfig = "e2e/component-styles.config.ts";
const journeyConfigs = browserConfigs().filter((config) => config !== requiredConfig);
const checks = "node --test ../.github/scripts/ui-contract-inventory.test.mjs";
const fetchBase =
  'git fetch --no-tags --depth=1 origin "$CMA_UI_CONTRACT_BASE"';
const runner = "node scripts/ui-contracts/run-browser.mjs run";
const ready = "!cancelled() && steps.browser_install.outcome == 'success'";
// The larger suite does not fit into one step.
const parts = { "e2e/ui-primitives.config.ts": ["1/3", "2/3", "3/3"] };
const commands = (config) =>
  parts[config]?.map((part) => `${runner} ${config} --part=${part}`) ?? [`${runner} ${config}`];

function verifyWorkflow(source, configs = journeyConfigs) {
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
  assert.equal(fetch.if, `${ready} && github.event.pull_request.base.sha != ''`);
  assert.equal(
    fetch.env?.CMA_UI_CONTRACT_BASE,
    integrity.env.CMA_UI_CONTRACT_BASE,
  );
  assert.equal(fetch["continue-on-error"], undefined);
  assert.equal(job.if, undefined);
  assert.equal(integrity.if, ready);
  for (const location of [job, integrity])
    assert.equal(location["continue-on-error"], undefined);
  for (const command of configs.flatMap(commands)) {
    const matches = job.steps.filter((step) => step.run === command);
    assert.equal(
      matches.length,
      1,
      `Execute the registered suite exactly once: ${command}`,
    );
    const [step] = matches;
    assert.equal(step.if, ready);
    assert.equal(step["continue-on-error"], undefined);
    assert.ok(
      step["timeout-minutes"] > 0,
      `Give ${command} an independent deadline`,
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

test("the component styles run once, and in the required workflow", () => {
  const runs = (source) =>
    Object.values(yaml.load(source).jobs)
      .flatMap((job) => job.steps)
      .map((step) => step.run)
      .filter((run) => run?.includes("component-styles"));
  assert.ok(browserConfigs().includes(requiredConfig));
  assert.deepEqual(runs(required), commands(requiredConfig));
  assert.deepEqual(runs(workflow), []);
});

test("the parts of a suite run every registered case once, in whole spec files", () => {
  for (const [config, names] of Object.entries(parts)) {
    const cases = names.map((part) => [...browserPart(config, part).keys()]);
    assert.ok(cases.every((part) => part.length > 0));
    assert.deepEqual(cases.flat().sort(), [...browserCoordinates(config).keys()].sort());
    const specs = cases.flatMap((part) => [...new Set(part.map((key) => JSON.parse(key)[2]))]);
    assert.equal(new Set(specs).size, specs.length);
  }
  for (const part of ["0/3", "4/3", "1"])
    assert.throws(() => browserPart("e2e/ui-primitives.config.ts", part), /Unknown part/);
});

test("rejects a removed or filtered workflow run and permissive failure", () => {
  for (const command of journeyConfigs.flatMap(commands)) {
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
