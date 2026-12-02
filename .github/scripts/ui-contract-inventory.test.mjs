import assert from "node:assert/strict";
import { execFileSync } from "node:child_process";
import { fileURLToPath } from "node:url";
import test from "node:test";
import {
  browserConfigs,
  browserCoordinates,
  contracts,
  validateInventory,
} from "../../web/scripts/ui-contracts/inventory.mjs";
import { verifyCoverageFloor } from "../../web/scripts/ui-contracts/coverage-floor.mjs";
import { verifyContractSources } from "../../web/scripts/ui-contracts/source-contracts.mjs";
import { verifyBrowserReport } from "../../web/scripts/ui-contracts/browser-report.mjs";
import { browserReport } from "../../web/scripts/ui-contracts/run-browser.mjs";

const root = fileURLToPath(new URL("../../web/", import.meta.url));

test("migrated entries use the actual primitive in the registered source", () => {
  verifyContractSources(root);
});

test("missing source, missing entry and a removed primitive import fail validation", () => {
  for (const change of [
    { source: "src/missing.tsx" },
    { entry: "MissingEntry" },
    { source: "src/shell/taskTitle.ts" },
  ]) {
    const inventory = structuredClone(contracts);
    const [entry] = inventory.entries;
    Object.assign(entry, change);
    assert.throws(
      () => verifyContractSources(root, inventory),
      /Missing migrated source|Missing migrated entry|Missing primitive import or usage/,
    );
  }
});

test("PR inventory keeps existing coverage and bounded exceptions", () => {
  const base = process.env.CMA_UI_CONTRACT_BASE;
  if (base) {
    assert.match(base, /^[a-f0-9]{40}$/);
    const previous = execFileSync(
      "git",
      ["show", `${base}:web/scripts/ui-contract-inventory.json`],
      {
        cwd: root,
        encoding: "utf8",
      },
    );
    verifyCoverageFloor(JSON.parse(previous));
  }
  for (const mutate of [
    (data) => data.entries.shift(),
    (data) => {
      data.entries[0].status = "planned";
    },
    (data) => {
      data.entries[0].source = "src/another-surface.tsx";
    },
    (data) => {
      data.entries[0].browser[0].cases.splice(1);
    },
    (data) => {
      data.exceptions[0].sites[0].count++;
    },
  ]) {
    const changed = structuredClone(contracts);
    mutate(changed);
    assert.throws(() => verifyCoverageFloor(contracts, changed));
  }
  const duplicate = structuredClone(contracts);
  duplicate.entries.push(duplicate.entries[0]);
  assert.throws(() => validateInventory(duplicate), /Duplicate contract ID/);
});

test("discovery refuses omitted spec, a partial matrix and changed runner settings", () => {
  const [config] = browserConfigs();
  const { report, status } = browserReport(config, false);
  assert.equal(status, 0);
  assert.equal(
    verifyBrowserReport(report, { root, config }),
    browserCoordinates(config).size,
  );
  for (const mutate of [
    (data) => data.suites.shift(),
    (data) => {
      data.suites[0].specs.splice(1);
    },
    (data) => {
      data.config.projects[0].retries++;
    },
    (data) => {
      data.config.workers++;
    },
    (data) => {
      data.config.forbidOnly = false;
    },
    (data) => {
      data.suites[0].specs[0].tests[0].expectedStatus = "skipped";
    },
    (data) => data.suites[0].specs.push(data.suites[0].specs[0]),
  ]) {
    const copy = structuredClone(report);
    mutate(copy);
    assert.throws(() => verifyBrowserReport(copy, { root, config }));
  }
});

test("runtime evidence rejects skipped, failed, expected-failure and retried cases", () => {
  const [config] = browserConfigs();
  const { report } = browserReport(config, false);
  for (const suite of report.suites)
    for (const spec of suite.specs)
      for (const run of spec.tests) run.results = [{ status: "passed" }];
  assert.equal(
    verifyBrowserReport(report, { root, config, run: true }),
    browserCoordinates(config).size,
  );
  for (const mutate of [
    (run) => {
      run.results[0].status = "skipped";
    },
    (run) => {
      run.results[0].status = "failed";
    },
    (run) => {
      run.expectedStatus = "failed";
    },
    (run) => run.results.push({ status: "passed" }),
    (run) => run.results.pop(),
  ]) {
    const copy = structuredClone(report);
    mutate(copy.suites[0].specs[0].tests[0]);
    assert.throws(() => verifyBrowserReport(copy, { root, config, run: true }));
  }
});
