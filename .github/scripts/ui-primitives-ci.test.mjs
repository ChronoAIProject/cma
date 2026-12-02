import assert from "node:assert/strict";
import { execFileSync, spawnSync } from "node:child_process";
import { mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { createRequire } from "node:module";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { fileURLToPath } from "node:url";
import test from "node:test";
import { loadUiContracts } from "../../web/scripts/ui-contracts/load.mjs";
import { migratedDirectoryConfig } from "../../web/scripts/eslint/migrated-ui-contracts.mjs";
import { jobRunning } from "./ci-web-jobs.mjs";

const web = new URL("../../web/", import.meta.url);
const read = (path) => readFileSync(new URL(path, import.meta.url), "utf8");
const workflow = read("../workflows/ci-web.yml");
const config = read("../../web/e2e/ui-primitives.config.ts");
const inventory = loadUiContracts(web);
const eslintConfig = read("../../web/eslint.config.js");
const name = "Local UI primitive contracts";
const command =
  "node node_modules/playwright/cli.js test --config e2e/ui-primitives.config.ts";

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
  const focusEntries = entries.filter(
    (entry) => entry.primitive === "useFocusRecovery",
  );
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
  for (const { browserSpec } of entries) {
    const matcher = browserSpec.startsWith("migration/")
      ? "migration/*.check.ts"
      : browserSpec;
    assert.ok(selection.includes(`'${matcher}'`), browserSpec);
  }
}

function verifyDiscovery(specs, entries) {
  for (const { browserSpec, scenario } of entries) {
    const cases = specs
      .filter(
        ({ file, title }) =>
          file === browserSpec &&
          (title === scenario || title.startsWith(`${scenario} `)),
      )
      .flatMap(({ tests }) => tests);
    assert.ok(cases.length, `The runner must discover ${scenario}`);
    for (const { expectedStatus } of cases)
      assert.equal(expectedStatus, "passed", `Disabled case: ${scenario}`);
  }
}

const migrationPrimitives = ["data", "state", "form"];

function verifyMigrationInventory(entries, source, discovery) {
  const allowed = [
    "useFocusRecovery",
    "useAsyncAction",
    ...migrationPrimitives,
  ];
  for (const entry of entries) {
    assert.ok(
      allowed.includes(entry.primitive),
      `Unknown primitive: ${entry.primitive}`,
    );
    if (
      !migrationPrimitives.includes(entry.primitive) &&
      !entry.browserSpec?.startsWith("migration/")
    )
      continue;
    assert.ok(["planned", "migrated"].includes(entry.status), entry.source);
    assert.match(entry.source, /^src\/(?:[\w-]+\/)*[\w.-]+\.tsx?$/);
    assert.ok(read(`../../web/${entry.source}`), entry.source);
    assert.ok(entry.scenario?.trim(), entry.source);
    if (entry.status === "planned") continue;

    assert.match(
      entry.browserSpec ?? "",
      /^(?:migration\/)?[\w.-]+\.check\.ts$/,
    );
    verifyConfig(source, [entry]);
    verifyDiscovery(discovery, [entry]);
  }
}

function collectedSpecs(suites) {
  return suites.flatMap((suite) => [
    ...suite.specs.map((spec) => ({ ...spec, file: suite.file })),
    ...collectedSpecs(suite.suites ?? []),
  ]);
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
  assert.match(
    eslintConfig,
    /['"]ui-contracts\/no-local-focus-recovery['"]:\s*['"]error['"]/,
  );
}

const output = execFileSync(
  process.execPath,
  [
    "node_modules/playwright/cli.js",
    "test",
    "--config",
    "e2e/ui-primitives.config.ts",
    "--list",
    "--reporter=json",
  ],
  { cwd: web, encoding: "utf8", timeout: 30_000 },
);
const discovery = collectedSpecs(JSON.parse(output).suites);

test("the Web gate executes the focus contracts with strict runner settings", () => {
  verifyWorkflow(workflow);
  verifyFocusSuite(inventory, discovery);
});

test("CI rejects omission, retries, permissive failure and undiscovered scenarios", () => {
  const migrated = migratedFocusEntries(inventory);
  const { browserSpec, scenario } = migrated[0];
  assert.throws(() =>
    verifyConfig(config.replace(`'${browserSpec}'`, ""), migrated),
  );
  assert.throws(() =>
    verifyConfig(config.replace("retries: 0", "retries: 1"), migrated),
  );
  assert.throws(() => verifyWorkflow(workflow.replace(command, "")));
  assert.throws(() =>
    verifyWorkflow(
      workflow.replace(
        `run: "${command}"`,
        `continue-on-error: true\n        run: "${command}"`,
      ),
    ),
  );
  assert.throws(() =>
    verifyDiscovery(
      discovery.filter(({ title }) => !title.startsWith(scenario)),
      migrated,
    ),
  );
});

test("Focus and Actions can share the inventory while each suite owns its contracts", () => {
  const mixed = [
    {
      issue: 4930,
      source: "src/operator/BindingHolds.tsx",
      primitive: "useAsyncAction",
      browserSpec: "binding-holds.check.ts",
      scenario:
        "LOCAL binding refresh admits one activation and preserves the next Tab stop",
      status: "migrated",
    },
    ...inventory,
    {
      issue: 5174,
      source: "src/operator/records.tsx",
      primitive: "useAsyncAction",
      browserSpec: "operations-activity-refresh.check.ts",
      scenario:
        "Operations Activity keeps keyboard focus through a failed refresh and retry",
      status: "migrated",
    },
  ];
  verifyFocusSuite(mixed, discovery);
  assert.throws(() => verifyFocusSuite(mixed, []), /The runner must discover/);
});

test("data, state and form inventory rows require a discovered, enabled browser case when migrated", () => {
  const specs = discovery;
  verifyMigrationInventory(inventory, config, specs);

  const browserSpec = "focus-recovery-pages.check.ts";
  const scenario =
    "LOCAL Agents inventory retry recovers to Refresh while reading";
  const disabled = specs.map((spec) =>
    spec.title.startsWith(scenario)
      ? {
          ...spec,
          tests: spec.tests.map((entry) => ({
            ...entry,
            expectedStatus: "skipped",
          })),
        }
      : spec,
  );
  for (const primitive of migrationPrimitives) {
    const planned = inventory.find(
      (entry) => entry.primitive === primitive && entry.status === "planned",
    );
    assert.ok(planned, `Register a ${primitive} contract`);
    const migrated = { ...planned, status: "migrated", browserSpec, scenario };
    verifyMigrationInventory([migrated], config, specs);
    assert.throws(() =>
      verifyMigrationInventory(
        [{ ...planned, status: "migrated" }],
        config,
        specs,
      ),
    );
    assert.throws(() =>
      verifyMigrationInventory(
        [migrated],
        config.replace(`'${browserSpec}'`, ""),
        specs,
      ),
    );
    assert.throws(
      () => verifyMigrationInventory([migrated], config, []),
      /The runner must discover/,
    );
    assert.throws(
      () => verifyMigrationInventory([migrated], config, disabled),
      /Disabled case/,
    );
  }
  assert.throws(
    () => verifyMigrationInventory([{ primitive: "date" }], config, specs),
    /Unknown primitive/,
  );
});

test("ESLint rejects primitive bypasses only in opted-in source files", async () => {
  const { ESLint } = createRequire(new URL("package.json", web))("eslint");
  const cwd = fileURLToPath(web);
  const filePath = "src/bots/migration-fixture.tsx";
  const eslint = new ESLint({
    cwd,
    overrideConfig: migratedDirectoryConfig(["src/bots/**/*.{ts,tsx}"]),
  });
  const fixtures = [
    ["no-local-focus-recovery", "document.body?.focus();"],
    ["no-local-focus-recovery", "document.body['focus']();"],
    ["no-local-abort-controller", "void new AbortController();"],
    ["no-local-abort-controller", "void new window['AbortController']();"],
    [
      "no-local-visibility-change",
      "document.addEventListener('visibilitychange', () => {});",
    ],
    [
      "no-local-visibility-change",
      "document.removeEventListener(`visibilitychange`, () => {});",
    ],
    [
      "no-local-visibility-change",
      "const visible = 'visibilitychange'; document.addEventListener(visible, () => {});",
    ],
    [
      "no-local-visibility-change",
      "const eventName = 'visibilitychange'; const alias = eventName; document.removeEventListener(alias, () => {});",
    ],
    ["no-local-visibility-change", "document.onvisibilitychange = null;"],
    ["no-direct-browser-storage", "sessionStorage.getItem('draft');"],
    [
      "no-direct-browser-storage",
      "window.localStorage.setItem('draft', 'text');",
    ],
    [
      "no-direct-browser-storage",
      "globalThis['sessionStorage'].removeItem('draft');",
    ],
    [
      "no-direct-browser-storage",
      "const { localStorage: storage } = window; storage.clear();",
    ],
    ["no-local-status-role", "export const status = <p role='status' />;"],
    ["no-local-status-role", "export const status = <p role={`status`} />;"],
  ];
  for (const [rule, code] of fixtures) {
    const [result] = await eslint.lintText(code, { filePath });
    assert.equal(result.errorCount, 1, code);
    assert.equal(result.messages[0].ruleId, `ui-contracts/${rule}`, code);
    assert.equal(result.messages[0].severity, 2, code);
  }

  const bypasses = fixtures
    .map(([, code]) => code)
    .filter((code) => !code.includes("export const status"))
    .join("\n");
  const defaults = new ESLint({ cwd });
  const [defaultResult] = await defaults.lintText(bypasses, { filePath });
  assert.equal(
    defaultResult.errorCount,
    0,
    defaultResult.messages.map(({ message }) => message).join("\n"),
  );
  for (const path of [
    "src/other/migration-fixture.tsx",
    "src/bots/migration-fixture.test.tsx",
  ]) {
    const [result] = await eslint.lintText(bypasses, { filePath: path });
    assert.equal(result.errorCount, 0, path);
  }

  const [valid] = await eslint.lintText(
    `
    export function render(
      localStorage: { value: string },
      window: { localStorage: string },
      AbortController: new () => object,
    ) {
      void new AbortController();
      const event = 'click';
      document.addEventListener(event, () => {});
      document.removeEventListener(event, () => {});
      return <p role="alert">{localStorage.value}{window.localStorage}</p>;
    }
  `,
    { filePath },
  );
  assert.equal(valid.errorCount, 0, JSON.stringify(valid.messages));
});

test("the browser gate rejects a registered contract skipped inside its test body", (t) => {
  const scratch = mkdtempSync(join(tmpdir(), "cma-ui-contract-results-"));
  t.after(() => rmSync(scratch, { force: true, recursive: true }));
  const browserSpec = "primitive.check.mjs";
  const scenario = "Registered browser contract";
  const fixture = join(scratch, browserSpec);
  const fixtureConfig = join(scratch, "playwright.config.mjs");
  const configPath = fileURLToPath(new URL("e2e/ui-primitives.config.ts", web));
  const reporterPath = fileURLToPath(
    new URL("e2e/ui-primitive-contract-reporter.mjs", web),
  );
  const playwright = createRequire(new URL("package.json", web)).resolve(
    "@playwright/test",
  );
  writeFileSync(
    fixtureConfig,
    `
      import base from ${JSON.stringify(configPath)};
      const reporter = Array.isArray(base.reporter)
        ? base.reporter.map(([name, options]) => name.endsWith('ui-primitive-contract-reporter.mjs')
          ? [${JSON.stringify(reporterPath)}, { contracts: ${JSON.stringify([{ browserSpec, scenario }])} }]
          : [name, options])
        : base.reporter;
      export default { ...base, testDir: '.', testMatch: '*.check.mjs',
        projects: [{ name: 'fixture' }], outputDir: 'results', webServer: undefined, reporter };
    `,
  );
  const run = (title, body) => {
    writeFileSync(
      fixture,
      `import playwright from ${JSON.stringify(playwright)};
       const { test } = playwright;
       test(${JSON.stringify(title)}, () => { ${body} });`,
    );
    const result = spawnSync(
      process.execPath,
      ["node_modules/playwright/cli.js", "test", "--config", fixtureConfig],
      { cwd: web, encoding: "utf8", timeout: 30_000 },
    );
    assert.ifError(result.error);
    return { code: result.status, output: result.stdout + result.stderr };
  };

  const passed = run(scenario, "");
  assert.equal(passed.code, 0, passed.output);

  const skipped = run(scenario, "test.skip(true, 'body-level skip');");
  assert.equal(skipped.code, 1, skipped.output);
  assert.match(skipped.output, /Registered browser contract.*skipped/);

  const missing = run("Different browser contract", "");
  assert.equal(missing.code, 1, missing.output);
  assert.match(missing.output, /Registered browser contract.*missing/);

  const failed = run(
    scenario,
    "test.fail(); throw new Error('expected failure');",
  );
  assert.equal(failed.code, 1, failed.output);
  assert.match(failed.output, /Registered browser contract.*failed/);
});
