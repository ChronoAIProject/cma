import assert from "node:assert/strict";
import { execFileSync } from "node:child_process";
import { readFileSync } from "node:fs";
import test from "node:test";
import { jobRunning } from "./ci-web-jobs.mjs";

const read = (path) => readFileSync(new URL(path, import.meta.url), "utf8");
const workflow = read("../workflows/ci-web.yml");
const config = read("../../web/e2e/ui-primitives.config.ts");
const inventory = JSON.parse(read("../../web/scripts/ui-contract-inventory.json"));
const eslintConfig = read("../../web/eslint.config.js");
const name = "Local UI primitive contracts";
const command = "node node_modules/playwright/cli.js test --config e2e/ui-primitives.config.ts";

function verifyWorkflow(source) {
  const entry = jobRunning(source, name)
    .split(`name: "${name}"`)[1]
    ?.split("\n      -")[0];
  assert.ok(entry?.split("\n").includes(`        run: "${command}"`));
  assert.doesNotMatch(entry, /continue-on-error|\bif:/);
  assert.match(entry, /timeout-minutes: 5/);
  assert.match(source, /node --test [^\n]*ui-primitives-ci\.test\.mjs/);
}

function migratedFocusEntries(entries) {
  const focusEntries = entries.filter((entry) => entry.primitive === "useFocusRecovery");
  for (const entry of focusEntries)
    assert.ok(["planned", "migrated"].includes(entry.status), entry.source);
  const migrated = focusEntries.filter((entry) => entry.status === "migrated");
  assert.ok(migrated.length, "Register at least one migrated focus contract");
  return migrated;
}

function verifyConfig(source, entries) {
  assert.match(source, /\bworkers: 1\b/);
  assert.match(source, /\bretries: 0\b/);
  assert.match(source, /\bforbidOnly: true\b/);
  const selection = source.match(/testMatch:\s*\[([^\]]*)\]/)?.[1];
  assert.ok(selection, "The browser config must name each contract file");
  for (const entry of entries)
    assert.ok(selection.includes(`'${entry.browserSpec}'`), entry.browserSpec);
}

function verifyDiscovery(list, entries) {
  for (const entry of entries) {
    const spec = read(`../../web/e2e/${entry.browserSpec}`);
    // Matrix cases are listed at the shared helper's source location.
    const matrixCase =
      spec.includes("operationsAccessibilityTest as test") &&
      spec.includes(`test('${entry.scenario}'`);
    assert.ok(
      list.split("\n").some((line) =>
        line.includes(entry.scenario) &&
        (line.includes(entry.browserSpec) || (matrixCase && line.includes("operations-a11y-matrix.ts:"))),
      ),
      `The runner must discover ${entry.scenario}`,
    );
  }
}

function verifyFocusSuite(entries, discovery) {
  const migrated = migratedFocusEntries(entries);
  verifyConfig(config, migrated);
  verifyDiscovery(discovery, migrated);
  for (const entry of migrated) {
    const implementation = read(`../../web/${entry.source}`);
    assert.ok(implementation.includes(`${entry.primitive}(`), entry.source);
    assert.ok(eslintConfig.includes(`'${entry.source}'`), entry.source);
  }
  assert.match(eslintConfig, /['"]ui-contracts\/no-local-focus-recovery['"]:\s*['"]error['"]/);
}

const discovery = execFileSync(
  process.execPath,
  ["node_modules/playwright/cli.js", "test", "--config", "e2e/ui-primitives.config.ts", "--list"],
  { cwd: new URL("../../web/", import.meta.url), encoding: "utf8" },
);

test("the Web gate executes the focus contracts with strict runner settings", () => {
  verifyWorkflow(workflow);
  verifyFocusSuite(inventory, discovery);
});

test("CI rejects omission, retries, permissive failure and undiscovered scenarios", () => {
  const migrated = migratedFocusEntries(inventory);
  const { browserSpec, scenario } = migrated[0];
  assert.throws(() => verifyConfig(config.replace(`'${browserSpec}'`, ""), migrated));
  assert.throws(() => verifyConfig(config.replace("retries: 0", "retries: 1"), migrated));
  assert.throws(() => verifyWorkflow(workflow.replace(command, "")));
  assert.throws(() =>
    verifyWorkflow(workflow.replace(`run: "${command}"`, `continue-on-error: true\n        run: "${command}"`)),
  );
  assert.throws(() =>
    verifyDiscovery(discovery.split("\n").filter((line) => !line.includes(scenario)).join("\n"), migrated),
  );
});

test("Focus and Actions can share the inventory while each suite owns its contracts", () => {
  const mixed = [
    {
      issue: 4930,
      source: "src/operator/BindingHolds.tsx",
      primitive: "useAsyncAction",
      browserSpec: "binding-holds.check.ts",
      scenario: "LOCAL binding refresh admits one activation and preserves the next Tab stop",
      status: "migrated",
    },
    ...inventory,
    {
      issue: 5174,
      source: "src/operator/records.tsx",
      primitive: "useAsyncAction",
      browserSpec: "operations-activity-refresh.check.ts",
      scenario: "Operations Activity keeps keyboard focus through a failed refresh and retry",
      status: "migrated",
    },
  ];
  verifyFocusSuite(mixed, discovery);
  assert.throws(() => verifyFocusSuite(mixed, ""), /The runner must discover/);
});
