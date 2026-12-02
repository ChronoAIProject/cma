import assert from "node:assert/strict";
import { mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { fileURLToPath } from "node:url";
import test from "node:test";
import { asyncStatusBrowserContract } from "./async-status-browser-ci.mjs";
import { runBrowserScenarios } from "./browser-contract-scenarios.mjs";
import { jobRunning } from "./ci-web-jobs.mjs";

const workflow = readFileSync(
  new URL("../workflows/ci-web.yml", import.meta.url),
  "utf8",
);
const suites = [
  {
    name: "Local async status contracts",
    id: "async_status",
    timeoutMinutes: 5,
    config: "async-status",
    evidence: "CMA_ASYNC_STATUS_EVIDENCE_DIR",
    directory: "cma-async-status",
    files: ["async-status"],
    command: "node ../.github/scripts/async-status-browser-ci.mjs",
  },
  {
    name: "Local Artifacts and Settings focus contracts",
    id: "artifacts_settings_focus",
    timeoutMinutes: 5,
    config: "artifacts-settings-focus",
    evidence: "CMA_ARTIFACTS_SETTINGS_EVIDENCE_DIR",
    directory: "cma-artifacts-settings-focus",
    files: ["artifacts-settings-focus"],
  },
  {
    name: "Local resource lifecycle contracts",
    id: "resource_lifecycle",
    timeoutMinutes: 8,
    config: "resource-lifecycle",
    evidence: "CMA_LIFECYCLE_EVIDENCE_DIR",
    directory: "cma-resource-lifecycle",
    files: [
      "resource-lifecycle-creation",
      "resource-lifecycle-progress",
      "files-batch-status",
      "resource-lifecycle-shell",
      "resource-lifecycle-overview",
      "resource-cpu-label",
      "resource-lifecycle-history",
      "resource-lifecycle-deletion",
      "agent-stop-deletion",
      "paused-agent-delete-guidance",
      "parked-runtime-status",
      "parked-task-deletion",
      "home-navigation-simplification",
      "retired-agent",
    ],
  },
  {
    name: "Local Sandbox status filter contracts",
    id: "sandbox_status_filter",
    timeoutMinutes: 5,
    config: "sandbox-status-filter",
    evidence: "CMA_SANDBOX_FILTER_EVIDENCE_DIR",
    directory: "cma-sandbox-filter",
    files: ["sandbox-status-filter", "sandbox-sidebar-scroll"],
  },
];

function invocation(suite) {
  return suite.command ?? `node node_modules/playwright/cli.js test --config e2e/${suite.config}.config.ts`;
}

function verify(workflow, config, suite) {
  const job = jobRunning(workflow, suite.name);
  const step = job.split(`name: "${suite.name}"`)[1]?.split("\n      -")[0];
  assert.ok(step, `Web must execute ${suite.config}`);
  assert.equal(
    step.match(/^\s*timeout-minutes: (\d+)$/m)?.[1],
    String(suite.timeoutMinutes),
  );
  assert.ok(step.includes(`id: ${suite.id}\n`));
  assert.ok(
    step.includes(
      `${suite.evidence}: "\${{ runner.temp }}/${suite.directory}"`,
    ),
  );
  const command = invocation(suite);
  const run = step
    .split("run: |\n")[1]
    ?.trim()
    .split("\n")
    .map((line) => line.trim());
  assert.deepEqual(run, [`${command} --list`, command]);
  assert.doesNotMatch(step, /continue-on-error|\bif:|CMA_E2E_BROWSER_PATH/);
  for (const prerequisite of [
    "Production build",
    "Install pinned local browser",
  ]) {
    const position = job.indexOf(`name: "${prerequisite}"`);
    assert.ok(position >= 0 && position < job.indexOf(`name: "${suite.name}"`));
  }
  assert.equal(job.match(/name: "Production build"/g)?.length, 1);
  assert.ok(
    workflow.includes("../.github/scripts/lifecycle-browser-ci.test.mjs"),
  );
  const upload = job
    .split(`if: "failure() && steps.${suite.id}.outcome == 'failure'"`)[1]
    ?.split("\n      -")[0];
  assert.ok(upload?.includes('uses: "actions/upload-artifact@'));
  assert.ok(upload?.includes(`path: "\${{ runner.temp }}/${suite.directory}"`));
  assert.match(upload, /retention-days: 1/);
  const selection = config.match(/testMatch:\s*(\[[\s\S]*?\]|'[^']*')/)?.[1];
  assert.deepEqual(
    [...selection.matchAll(/'([^']+)'/g)].map((match) => match[1]),
    suite.files.map((file) => `${file}.check.ts`),
  );
  if (suite.id === "async_status") {
    assert.doesNotMatch(
      config,
      /\b(?:testIgnore|grep|grepInvert|shard|testList|testListInvert|repeatEach)\b|\.\.\./,
      "AsyncStatus config cannot add discovery filters or spreads",
    );
    assert.equal([...config.matchAll(/\btestMatch['"]?\s*:/g)].length, 1);
    assert.equal([...config.matchAll(/\bprojects['"]?\s*:/g)].length, 1);
    requireLiteral(config, "testDir", "'.'");
  }
  for (const contract of [
    /projects: browserProjects\(\)/,
    /workers: 1/,
    /retries: 0/,
    /forbidOnly: true/,
    /reporter: 'list'/,
    /webServer: \{/,
    /reuseExistingServer: false/,
    /--strictPort/,
    /serviceWorkers: 'block'/,
    /trace: 'retain-on-failure'/,
    /screenshot: 'only-on-failure'/,
    /preview.protocol !== 'http:'/,
    /\['127\.0\.0\.1', 'localhost'\]\.includes\(preview.hostname\)/,
    /!preview.port/,
    /preview.username/,
    /preview.password/,
    /preview.pathname !== '\/'/,
    /preview.search/,
    /preview.hash/,
  ])
    assert.match(config, contract);
  assert.ok(config.includes(`process.env.${suite.evidence}`));
}

for (const suite of suites) {
  const config = readFileSync(
    new URL(`../../web/e2e/${suite.config}.config.ts`, import.meta.url),
    "utf8",
  );
  test(`Web runs every ${suite.config} case using the existing build and an owned preview`, () =>
    verify(workflow, config, suite));
  if (suite.config === "resource-lifecycle") {
    test("resource-lifecycle cannot omit files-batch-status", () => {
      const omitted = config.replace(/^ *'files-batch-status\.check\.ts',\n/m, "");
      assert.notEqual(omitted, config);
      assert.throws(() => verify(workflow, omitted, suite), {
        code: "ERR_ASSERTION",
        operator: "deepStrictEqual",
      });
    });
  }
  test(`${suite.config} cannot be omitted, filtered, masked or retried`, () => {
    const command = invocation(suite);
    for (const replacement of [
      "",
      `${command} --grep subset`,
      `${command} || true`,
      `${command} --retries=1`,
      `${command} --pass-with-no-tests`,
      `${command} --list`,
    ])
      assert.throws(() =>
        verify(workflow.replaceAll(command, replacement), config, suite),
      );
    assert.throws(() =>
      verify(
        workflow.replace(
          `id: ${suite.id}`,
          `continue-on-error: true\n        id: ${suite.id}`,
        ),
        config,
        suite,
      ),
    );
    for (const [from, to] of [
      [`'${suite.files[0]}.check.ts'`, "'omitted.check.ts'"],
      ["workers: 1", "workers: 4"],
      ["retries: 0", "retries: 1"],
      ["reuseExistingServer: false", "reuseExistingServer: true"],
      ["trace: 'retain-on-failure'", "trace: 'off'"],
    ])
      assert.throws(() => verify(workflow, config.replace(from, to), suite));
  });
}

test("async status discovery rejects a config that filters the Consumer cases", () => {
  const suite = suites.find(({ id }) => id === "async_status");
  const config = readFileSync(
    new URL("../../web/e2e/async-status.config.ts", import.meta.url),
    "utf8",
  );
  assert.throws(
    () =>
      verify(
        workflow,
        config.replace("  testDir:", "  grepInvert: /Consumer skill picker/,\n  testDir:"),
        suite,
      ),
    /discovery filters/,
  );
});

test("AsyncStatus requires every discovered scenario to execute successfully", (t) => {
  const web = fileURLToPath(new URL("../../web/", import.meta.url));
  const directory = mkdtempSync(join(web, ".async-status-discovery-"));
  t.after(() => rmSync(directory, { recursive: true }));
  const config = join(directory, "playwright.config.ts");
  const spec = join(directory, asyncStatusBrowserContract.file);
  const contract = { ...asyncStatusBrowserContract, config };
  const baseConfig = `export default {
      testDir: '.',
      testMatch: ${JSON.stringify(contract.file)},
      projects: [{ name: 'chromium' }],
      outputDir: './results',
      workers: 1,
    };`;
  const register = (title, body = "") => `test(${JSON.stringify(title)}, async () => {${body}});`;
  const otherCases = contract.titles.slice(1).map((title) => register(title)).join("\n");
  const source = 'import { test } from "@playwright/test";\n';
  writeFileSync(spec, source + register(contract.titles[0]) + "\n" + otherCases);
  writeFileSync(
    config,
    baseConfig.replace("workers: 1,", "workers: 1,\n      grepInvert: /Consumer skill picker/,"),
  );
  assert.throws(() => runBrowserScenarios(contract, true), /complete scenario matrix/);
  writeFileSync(config, baseConfig);
  writeFileSync(spec, source + `void ${JSON.stringify(contract.titles[0])};\n` + otherCases);
  assert.throws(() => runBrowserScenarios(contract, true), /complete scenario matrix/);
  writeFileSync(spec, source + register(contract.titles[0], "test.skip();") + "\n" + otherCases);
  runBrowserScenarios(contract, true);
  assert.throws(() => runBrowserScenarios(contract, false), /Expected to run.*Consumer skill picker/);
});

const documentConfig = readFileSync(
  new URL("../../web/e2e/documents.config.ts", import.meta.url),
  "utf8",
);
const documentFiles = [
  "documents-unsaved.check.ts",
  "documents-legacy-history.check.ts",
  "documents-creation.check.ts",
  "documents-image-insertion.check.ts",
  "documents-markdown-round-trip.check.ts",
  "documents-outline.check.ts",
  "documents-quota.check.ts",
  "documents-editor-validation.check.ts",
];
const documentCommand = `npx playwright test --config e2e/documents.config.ts ${documentFiles.join(" ")}`;

function requireLiteral(config, property, value) {
  const entries = config.matchAll(
    new RegExp(
      `(?:^|[,{\\n])\\s*['"]?${property}['"]?\\s*:\\s*([^,\\n]+)`,
      "g",
    ),
  );
  assert.deepEqual(
    [...entries].map((entry) => entry[1].trim()),
    [value],
    `Browser config must set ${property} exactly once to ${value}`,
  );
}

const desktopConfig = readFileSync(
  new URL("../../web/e2e/desktop-conversation.config.ts", import.meta.url),
  "utf8",
);
const desktopCommand = "npx playwright test --config e2e/desktop-conversation.config.ts";
const keyboardFiles = [
  "command-search-selection.check.ts",
  "gateway-docs-fragment.check.ts",
];

function verifyDesktopKeyboard(workflow, config) {
  const name = "Desktop and conversation browser layout";
  const job = jobRunning(workflow, name);
  const step = job.split(`name: "${name}"`)[1]?.split("\n      -")[0];
  assert.equal(step?.match(/^\s*run: "([^"\n]+)"\s*$/m)?.[1], desktopCommand);
  assert.doesNotMatch(step, /continue-on-error|\bif:/);
  const build = job.indexOf('name: "Production build"');
  assert.ok(build >= 0 && build < job.indexOf(desktopCommand));
  assert.doesNotMatch(config, /\b(?:testIgnore|grep|grepInvert|projects|shard|repeatEach)\b|\.\.\./);
  assert.equal([...config.matchAll(/\btestMatch['"]?\s*:/g)].length, 1);
  const selection = config.match(/testMatch:\s*\[([\s\S]*?)\]/)?.[1] ?? "";
  const files = [...selection.matchAll(/'([^']+)'/g)].map((match) => match[1]);
  for (const file of keyboardFiles)
    assert.ok(files.includes(file), `Desktop config must discover ${file}`);
  requireLiteral(config, "testDir", "'.'");
  requireLiteral(config, "retries", "0");
  requireLiteral(config, "forbidOnly", "true");
}

test("Web runs the shell keyboard regressions after the production build", () =>
  verifyDesktopKeyboard(workflow, desktopConfig));
test("shell keyboard regressions cannot be omitted or filtered", () => {
  for (const file of keyboardFiles)
    assert.throws(() =>
      verifyDesktopKeyboard(workflow, desktopConfig.replace(`'${file}'`, "'other.check.ts'")),
    );
  assert.throws(() =>
    verifyDesktopKeyboard(workflow.replace(desktopCommand, `${desktopCommand} --grep subset`), desktopConfig),
  );
});

function verifyDocuments(
  workflow,
  config,
  name = "Document navigation and creation recovery",
  files = documentFiles,
) {
  const command = `npx playwright test --config e2e/documents.config.ts ${files.join(" ")}`;
  const job = jobRunning(workflow, name);
  const step = job
    .split(`name: "${name}"`)[1]
    ?.split("\n      -")[0];
  assert.ok(step, `Web must execute ${name}`);
  assert.equal(step.match(/^\s*run: "([^"\n]+)"\s*$/m)?.[1], command);
  assert.doesNotMatch(step, /continue-on-error|\bif:/);
  assert.match(step, /^\s*timeout-minutes:\s*5\s*$/m);
  const build = job.indexOf('name: "Production build"');
  assert.ok(build >= 0 && build < job.indexOf(command));
  assert.doesNotMatch(
    config,
    /\b(?:testIgnore|grep|grepInvert|projects|shard|testList|testListInvert|repeatEach)\b|\.\.\./,
    "The fixed document suite must not add discovery filters, project overrides or spreads without updating this guard",
  );
  assert.equal([...config.matchAll(/\btestMatch['"]?\s*:/g)].length, 1);
  const selection = config.match(/testMatch:\s*\[([\s\S]*?)\]/)?.[1] ?? "";
  const selected = [...selection.matchAll(/'([^']+)'/g)].map(
    (match) => match[1],
  );
  for (const file of files)
    assert.ok(selected.includes(file), `Document config must discover ${file}`);
  for (const [property, value] of [
    ["testDir", "'.'"],
    ["workers", "1"],
    ["retries", "0"],
    ["forbidOnly", "true"],
    ["reuseExistingServer", "false"],
  ])
    requireLiteral(config, property, value);
  assert.match(config, /--strictPort/);
}

test("Web executes every selected document recovery file after the production build", () =>
  verifyDocuments(workflow, documentConfig));
test("Web runs the document clipboard round-trip after the production build", () => {
  const name = "Document clipboard round-trip checks";
  const file = "documents-paste.check.ts";
  const verifyPaste = (workflow, config) => verifyDocuments(workflow, config, name, [file]);
  verifyPaste(workflow, documentConfig);
  assert.throws(() => verifyPaste(workflow.replace(` ${file}`, ""), documentConfig));
  assert.throws(() =>
    verifyPaste(workflow, documentConfig.replace(`'${file}'`, "'omitted.check.ts'")),
  );
});
test("document recovery cannot be omitted, filtered, masked or retried", () => {
  for (const file of documentFiles) {
    assert.throws(() =>
      verifyDocuments(workflow.replace(` ${file}`, ""), documentConfig),
    );
    assert.throws(() =>
      verifyDocuments(
        workflow,
        documentConfig.replace(`'${file}'`, "'omitted.check.ts'"),
      ),
    );
  }
  for (const suffix of [
    " --grep subset",
    " --project subset",
    " --shard 1/2",
    " --retries=1",
    " --pass-with-no-tests",
    " --list",
    " || true",
  ])
    assert.throws(() =>
      verifyDocuments(
        workflow.replace(documentCommand, documentCommand + suffix),
        documentConfig,
      ),
    );
  assert.throws(() =>
    verifyDocuments(workflow.replace(documentCommand, ""), documentConfig),
  );
  for (const modifier of ["if: false", "continue-on-error: true"])
    assert.throws(() =>
      verifyDocuments(
        workflow.replace(
          `run: "${documentCommand}"`,
          `${modifier}\n        run: "${documentCommand}"`,
        ),
        documentConfig,
      ),
    );
  for (const [from, to] of [
    ["testDir: '.'", "testDir: '../src'"],
    ["workers: 1", "workers: 4"],
    ["workers: 1", "workers: 10"],
    ["workers: 1", "workers: 1.5"],
    ["workers: 1", "workers: 1e1"],
    ["workers: 1", "workers: 1 + 9"],
    ["workers: 1,", "workers: 1,\n  workers: 10,"],
    ["retries: 0", "retries: 1"],
    ["retries: 0", "retries: 0 || 1"],
    ["forbidOnly: true", "forbidOnly: false"],
    ["forbidOnly: true", "forbidOnly: true && false"],
    ["reuseExistingServer: false", "reuseExistingServer: true"],
    ["reuseExistingServer: false", "reuseExistingServer: false || true"],
  ])
    assert.throws(() =>
      verifyDocuments(workflow, documentConfig.replace(from, to)),
    );
});

test("document discovery rejects unaccounted exclusions and project overrides", () => {
  for (const setting of [
    "testIgnore: '**/documents-creation.check.ts',",
    "'testIgnore': '**/documents-creation.check.ts',",
    '"testIgnore": "**/documents-creation.check.ts",',
    "grep: /unsaved/ ,",
    "grepInvert: /creation/ ,",
    "projects: [{ testIgnore: '**/documents-creation.check.ts' }],",
    "projects: [{ testMatch: 'documents-unsaved.check.ts' }],",
    "testMatch: ['documents-unsaved.check.ts'],",
    "shard: { current: 1, total: 2 },",
    "repeatEach: 0,",
    "testList: 'subset.txt',",
    "testListInvert: 'excluded.txt',",
    "...{ testIgnore: '**/documents-creation.check.ts' },",
    "...narrowedConfig,",
  ])
    assert.throws(() =>
      verifyDocuments(
        workflow,
        documentConfig.replace("  testDir:", `  ${setting}\n  testDir:`),
      ),
    );
});
