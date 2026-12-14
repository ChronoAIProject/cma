import assert from "node:assert/strict";
import { execFileSync } from "node:child_process";
import { mkdirSync, mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { createRequire } from "node:module";
import { join, dirname, relative, resolve } from "node:path";
import { fileURLToPath } from "node:url";
import test from "node:test";
import {
  browserConfigs,
  browserCoordinates,
  contracts,
  validateInventory,
} from "../../web/scripts/ui-contracts/inventory.mjs";
import {
  loadCoverageBaseline,
  verifyCoverageFloor,
} from "../../web/scripts/ui-contracts/coverage-floor.mjs";
import { verifyContractSources } from "../../web/scripts/ui-contracts/source-contracts.mjs";
import { verifyBrowserReport } from "../../web/scripts/ui-contracts/browser-report.mjs";
import { browserReport } from "../../web/scripts/ui-contracts/run-browser.mjs";

const root = fileURLToPath(new URL("../../web/", import.meta.url));
const require = createRequire(
  new URL("../../web/package.json", import.meta.url),
);

test("session and history contracts register every viewport and theme", () => {
  const config = "e2e/ui-primitives.config.ts";
  const registered = browserCoordinates(config);
  const scenarios = [
    [
      "account-session-continuity",
      "LOCAL renewed browser session followed by revocation",
    ],
    [
      "account-session-continuity",
      "LOCAL renewed browser session followed by logout race",
    ],
    [
      "documents-unsaved",
      "LOCAL unsaved Back restores an older entry without the app history marker",
    ],
  ];
  for (const [spec, title] of scenarios) {
    for (const width of [390, 1600]) {
      for (const theme of ["light", "dark"]) {
        const fullTitle = `${title} at ${width}px in ${theme}`;
        const key = JSON.stringify([
          config,
          "chromium",
          `e2e/${spec}.check.ts`,
          fullTitle,
        ]);
        assert.ok(
          registered.has(key),
          `Missing session or history browser contract: ${fullTitle}`,
        );
      }
    }
  }
});

test("requires auxiliary Agent prompt support through a completed browser case", () => {
  const config = "e2e/ui-primitives.config.ts";
  const file = "e2e/migration/s2b-10d.check.ts";
  const title =
    "checks prompt support once per menu opening and discards a closed menu read";
  const key = JSON.stringify([config, "chromium", file, title]);
  assert.ok(browserCoordinates(config).has(key), "Missing auxiliary Agent contract");
  const { report, status } = browserReport(config, false);
  assert.equal(status, 0);
  const suite = report.suites.find((suite) => `e2e/${suite.file}` === file);
  const spec = suite.specs.find((spec) => spec.title === title);
  const run = spec.tests.find((test) => test.projectName === "chromium");
  verifyBrowserReport(report, { root, config });
  for (const suite of report.suites)
    for (const spec of suite.specs)
      for (const test of spec.tests) test.results = [{ status: "passed" }];
  verifyBrowserReport(report, { root, config, run: true });
  run.results = [{ status: "skipped" }];
  assert.throws(() => verifyBrowserReport(report, { root, config, run: true }), /Contract failed/);
  run.expectedStatus = "skipped";
  assert.throws(() => verifyBrowserReport(report, { root, config }), /Disabled contract case/);
  suite.specs.splice(suite.specs.indexOf(spec), 1);
  assert.throws(() => verifyBrowserReport(report, { root, config }), /Missing contract case/);
});

test("migrated entries use the actual primitive in the registered source", () => {
  verifyContractSources(root);
});

test("migrated focus and action sources resolve to active ESLint guards", async () => {
  const { ESLint } = require("eslint");
  const eslint = new ESLint({ cwd: root });
  for (const [check, rule] of [
    ["focus", "ui-contracts/no-local-focus-recovery"],
    ["action", "ui-contracts/require-action-handle"],
  ]) {
    const sources = new Set(
      contracts.entries
        .filter(
          ({ status, checks }) =>
            status === "migrated" && checks.includes(check),
        )
        .map(({ source }) => source),
    );
    for (const source of sources) {
      const config = await eslint.calculateConfigForFile(source);
      assert.equal(
        config?.rules[rule]?.[0],
        2,
        `${source} must enable ${rule}`,
      );
    }
  }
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
  if (base) verifyCoverageFloor(loadCoverageBaseline(base));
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

test("the historical floor protects migrated slice browser coverage", () => {
  const revision = execFileSync("git", ["rev-parse", "HEAD"], {
    cwd: root,
    encoding: "utf8",
  }).trim();
  const base = loadCoverageBaseline(revision);
  const historicalSlice = base.entries.find(
    ({ id, status, browser }) =>
      id.startsWith("slice-") &&
      status === "migrated" &&
      browser[0]?.cases.length > 1,
  );
  assert.ok(
    historicalSlice,
    "The baseline must include a migrated slice matrix",
  );
  const { id } = historicalSlice;
  const removed = structuredClone(base);
  removed.entries = removed.entries.filter((entry) => entry.id !== id);
  assert.throws(() => verifyCoverageFloor(base, removed), /Removed or demoted/);

  const demoted = structuredClone(base);
  demoted.entries.find((entry) => entry.id === id).status = "planned";
  assert.throws(() => verifyCoverageFloor(base, demoted), /Removed or demoted/);

  const missingCell = structuredClone(base);
  missingCell.entries.find((entry) => entry.id === id).browser[0].cases.pop();
  assert.throws(
    () => verifyCoverageFloor(base, missingCell),
    /Removed browser matrix case/,
  );

  const expanded = structuredClone(base);
  expanded.entries
    .find((entry) => entry.id === id)
    .browser[0].cases.push({ project: "chromium", suffix: " additional case" });
  assert.doesNotThrow(() => verifyCoverageFloor(base, expanded));
});

test("the legacy floor protects slice descriptors alongside central entries", (t) => {
  const cwd = mkdtempSync(join(root, ".contract-floor-"));
  t.after(() => rmSync(cwd, { recursive: true, force: true }));
  const git = (...args) => execFileSync("git", args, { cwd, encoding: "utf8" });
  const central = {
    issue: 5023,
    source: "src/Legacy.tsx",
    primitive: "data",
    status: "migrated",
    browserSpec: "legacy.check.ts",
    scenario: "legacy central scenario",
  };
  const descriptor = {
    ...central,
    issue: 5390,
    source: "src/Slice.tsx",
    browserSpec: "migration/example.check.ts",
    scenario: "legacy slice scenario",
    cases: [
      { project: "chromium", suffix: " light" },
      { project: "chromium", suffix: " dark" },
    ],
  };
  for (const [file, contents] of [
    ["scripts/ui-contract-inventory.json", JSON.stringify([central])],
    ["scripts/ui-contracts/example-slice.json", JSON.stringify([descriptor])],
    ["src/Slice.tsx", ""],
    ["e2e/migration/example.check.ts", ""],
  ]) {
    const path = join(cwd, "web", file);
    mkdirSync(dirname(path), { recursive: true });
    writeFileSync(path, contents);
  }
  git("init", "--quiet");
  git("add", "web");
  git(
    "-c",
    "user.name=Fixture",
    "-c",
    "user.email=fixture@example.test",
    "-c",
    "commit.gpgSign=false",
    "-c",
    "core.hooksPath=/dev/null",
    "commit",
    "--quiet",
    "-m",
    "Register synthetic UI coverage",
  );
  const base = loadCoverageBaseline(git("rev-parse", "HEAD").trim(), cwd);
  const entries = [central, descriptor].map((row) => ({
    ...row,
    browser: [
      {
        config: "e2e/ui-primitives.config.ts",
        spec: `e2e/${row.browserSpec}`,
        title: row.scenario,
        cases: row.cases ?? [{ project: "chromium", suffix: "" }],
      },
    ],
  }));
  const [centralEntry, sliceEntry] = entries;
  assert.doesNotThrow(() => verifyCoverageFloor(base, { entries }));
  assert.throws(
    () => verifyCoverageFloor(base, { entries: [centralEntry] }),
    /Removed original contract/,
  );
  assert.throws(
    () =>
      verifyCoverageFloor(base, {
        entries: [centralEntry, { ...sliceEntry, status: "planned" }],
      }),
    /Removed original contract/,
  );
  sliceEntry.browser[0].cases = sliceEntry.browser[0].cases.slice(0, 1);
  assert.throws(
    () => verifyCoverageFloor(base, { entries }),
    /Removed browser matrix case/,
  );
});

function registeredCase(report, config) {
  const [, project, file, title] = JSON.parse(
    browserCoordinates(config).keys().next().value,
  );
  const suite = report.suites.find((suite) => `e2e/${suite.file}` === file);
  const spec = suite?.specs.find((spec) => spec.title === title);
  const run = spec?.tests.find((run) => run.projectName === project);
  assert.ok(
    run,
    "Discovery must include the inventory case selected for mutation",
  );
  return { suite, spec, run };
}

test("discovery refuses omitted spec, a partial matrix and changed runner settings", () => {
  const [config] = browserConfigs();
  const { report, status } = browserReport(config, false);
  assert.equal(status, 0);
  assert.equal(
    verifyBrowserReport(report, { root, config }),
    browserCoordinates(config).size,
  );
  for (const mutate of [
    (data, { suite }) => data.suites.splice(data.suites.indexOf(suite), 1),
    (_data, { suite, spec }) => {
      suite.specs.splice(suite.specs.indexOf(spec), 1);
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
    (_data, { run }) => {
      run.expectedStatus = "skipped";
    },
    (_data, { suite, spec }) => suite.specs.push(spec),
  ]) {
    const copy = structuredClone(report);
    mutate(copy, registeredCase(copy, config));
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
    mutate(registeredCase(copy, config).run);
    assert.throws(() => verifyBrowserReport(copy, { root, config, run: true }));
  }
});

test("requires the shared fixture suites and both Menu motion projects", () => {
  const suites = [
    [
      "e2e/component-catalogue.config.ts",
      "e2e/component-catalogue.check.ts",
      "",
      19,
    ],
    ["e2e/form-foundation.config.ts", "e2e/form-foundation.check.ts", "", 3],
    ["e2e/authorized-query.config.ts", "e2e/authorized-query.check.ts", "", 3],
    [
      "e2e/authorized-query.config.ts",
      "e2e/resource-query-identity.check.ts",
      "",
      1,
    ],
    [
      "e2e/structured-validation.config.ts",
      "e2e/structured-validation.check.ts",
      "",
      4,
    ],
    [
      "e2e/migration/s2a-02.config.ts",
      "e2e/migration/s2a-02.check.ts",
      "normal-motion",
      15,
    ],
    [
      "e2e/migration/s2a-02.config.ts",
      "e2e/migration/s2a-02.check.ts",
      "reduced-motion",
      15,
    ],
    ["e2e/migration/s2a-03.config.ts", "e2e/migration/s2a-03.check.ts", "", 2],
    [
      "e2e/migration/tabs-tooltip-followup.config.ts",
      "e2e/migration/tabs-tooltip-followup.check.ts",
      "",
      3,
    ],
  ];
  for (const [config, spec, project, count] of suites) {
    const keys = [...browserCoordinates(config).keys()].map((key) =>
      JSON.parse(key),
    );
    assert.ok(
      keys.filter(([, name, file]) => name === project && file === spec)
        .length >= count,
      `Required browser cases: ${config} / ${project} / ${spec}`,
    );
  }
});

test("shared fixture discovery and execution reject missing, disabled and skipped cases", () => {
  for (const config of new Set(
    contracts.browserSuites.map((suite) => suite.config),
  )) {
    const { report, status } = browserReport(config, false);
    assert.equal(status, 0);
    const coordinates = browserCoordinates(config);
    const count = coordinates.size;
    assert.equal(verifyBrowserReport(report, { root, config }), count);
    const fullyRegisteredSpecs = new Set(
      contracts.browserSuites
        .filter((suite) => suite.config === config)
        .map((suite) => suite.spec),
    );
    const registeredFiles = [...coordinates.keys()].map(
      (key) => JSON.parse(key)[2],
    );
    const discovered = [];
    let sharedCase;
    function collect(suite) {
      for (const spec of suite.specs ?? [])
        for (const run of spec.tests) discovered.push(run);
      for (const child of suite.suites ?? []) collect(child);
    }
    for (const suite of report.suites) {
      const start = discovered.length;
      collect(suite);
      const file = relative(
        root,
        resolve(report.config.rootDir, suite.file),
      ).replaceAll("\\", "/");
      if (fullyRegisteredSpecs.has(file)) {
        assert.equal(
          discovered.length - start,
          registeredFiles.filter((registered) => registered === file).length,
          `Discovered cases must match the shared suite for ${file}`,
        );
        sharedCase ??= { suite, run: discovered[start] };
      }
    }
    for (const run of discovered) run.results = [{ status: "passed" }];
    assert.equal(
      verifyBrowserReport(report, { root, config, run: true }),
      count,
    );
    assert.ok(sharedCase?.run, "Discovery must include a shared fixture case");
    const { suite, run: first } = sharedCase;
    first.results = [];
    assert.throws(
      () => verifyBrowserReport(report, { root, config, run: true }),
      /Expected a single attempt/,
    );
    first.results = [{ status: "skipped" }];
    assert.throws(
      () => verifyBrowserReport(report, { root, config, run: true }),
      /Contract failed/,
    );
    first.expectedStatus = "skipped";
    assert.throws(
      () => verifyBrowserReport(report, { root, config }),
      /Disabled contract case/,
    );
    first.expectedStatus = "passed";
    report.suites.splice(report.suites.indexOf(suite), 1);
    assert.throws(
      () => verifyBrowserReport(report, { root, config }),
      /Missing contract case/,
    );
  }
});

test("the coverage floor protects shared fixture titles and motion projects", () => {
  for (const mutate of [
    (data) => data.browserSuites.shift(),
    (data) => data.browserSuites.find((suite) => suite.spec.endsWith("component-catalogue-feedback.check.ts")).titles.shift(),
    (data) => data.browserSuites[0].titles.pop(),
    (data) =>
      data.browserSuites
        .find((suite) => suite.projects.length === 2)
        .projects.pop(),
  ]) {
    const changed = structuredClone(contracts);
    mutate(changed);
    assert.throws(
      () => verifyCoverageFloor(contracts, changed),
      /Removed required browser case/,
    );
  }
});
