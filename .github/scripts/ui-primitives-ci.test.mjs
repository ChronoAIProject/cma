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

function verifyConfig(source) {
  assert.match(source, /\bworkers: 1\b/);
  assert.match(source, /\bretries: 0\b/);
  assert.match(source, /\bforbidOnly: true\b/);
  const selection = source.match(/testMatch:\s*\[([^\]]*)\]/)?.[1];
  assert.ok(selection, "The browser config must name each contract file");
  for (const entry of inventory) {
    assert.ok(["planned", "migrated"].includes(entry.status));
    if (entry.status === "migrated")
      assert.ok(selection.includes(`'${entry.browserSpec}'`), entry.browserSpec);
  }
}

function verifyDiscovery(list) {
  for (const entry of inventory.filter((item) => item.status === "migrated")) {
    assert.ok(
      list.split("\n").some((line) => line.includes(entry.browserSpec) && line.includes(entry.scenario)),
      `The runner must discover ${entry.scenario}`,
    );
  }
}

test("the Web gate executes the browser contracts with strict runner settings", () => {
  verifyWorkflow(workflow);
  verifyConfig(config);
  for (const entry of inventory.filter((item) => item.status === "migrated")) {
    const implementation = read(`../../web/${entry.source}`);
    assert.ok(implementation.includes(`${entry.primitive}(`), entry.source);
    assert.ok(eslintConfig.includes(`'${entry.source}'`), entry.source);
  }
  assert.match(eslintConfig, /['"]ui-contracts\/no-local-focus-recovery['"]:\s*['"]error['"]/);
});

test("CI rejects omission, retries, permissive failure and undiscovered scenarios", () => {
  const browserSpec = inventory[0].browserSpec;
  assert.throws(() => verifyConfig(config.replace(`'${browserSpec}'`, "")));
  assert.throws(() => verifyConfig(config.replace("retries: 0", "retries: 1")));
  assert.throws(() => verifyWorkflow(workflow.replace(command, "")));
  assert.throws(() =>
    verifyWorkflow(workflow.replace(`run: "${command}"`, `continue-on-error: true\n        run: "${command}"`)),
  );

  const discovery = execFileSync(
    process.execPath,
    ["node_modules/playwright/cli.js", "test", "--config", "e2e/ui-primitives.config.ts", "--list"],
    { cwd: new URL("../../web/", import.meta.url), encoding: "utf8" },
  );
  verifyDiscovery(discovery);
  assert.throws(() =>
    verifyDiscovery(discovery.split("\n").filter((line) => !line.includes(inventory[0].scenario)).join("\n")),
  );
});
