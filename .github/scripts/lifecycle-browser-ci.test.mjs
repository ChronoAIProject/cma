import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import test from "node:test";
import { jobRunning } from "./ci-web-jobs.mjs";
import { browserShardCases } from "../../web/scripts/ci-browser-inventory.mjs";

const workflow = readFileSync(
  new URL("../workflows/ci-web.yml", import.meta.url),
  "utf8",
);
const journeys = readFileSync(new URL("../workflows/ci-web-journeys.yml", import.meta.url), "utf8");
const suites = [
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
    name: "Local Sandbox status filter contracts",
    id: "sandbox_status_filter",
    timeoutMinutes: 5,
    config: "sandbox-status-filter",
    evidence: "CMA_SANDBOX_FILTER_EVIDENCE_DIR",
    directory: "cma-sandbox-filter",
    files: ["sandbox-status-filter", "sandbox-sidebar-scroll"],
  },
];

/** The spec files a config selects, in its own order. */
function configFiles(config) {
  const selection = config.match(/testMatch:\s*(\[[\s\S]*?\]|'[^']*')/)?.[1];
  return [...selection.matchAll(/'([^']+)'/g)].map((match) => match[1]);
}

/** One worker, no retries, an owned loopback preview and evidence for failures. */
function verifyConfig(config, evidence) {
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
  assert.ok(config.includes(`process.env.${evidence}`));
}

function invocation(suite) {
  return `node node_modules/playwright/cli.js test --config e2e/${suite.config}.config.ts --global-timeout=285000`;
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
  assert.deepEqual(run, [command.replace(/--global-timeout=\d+$/, "--list"), command]);
  assert.deepEqual(step.match(/\bif:.*/g), ["if: *web_lifecycle_ready"]);
  assert.doesNotMatch(step, /continue-on-error|CMA_E2E_BROWSER_PATH/);
  for (const prerequisite of [
    "Production build",
    "Install pinned local browser",
  ]) {
    const position = job.indexOf(`name: "${prerequisite}"`);
    assert.ok(position >= 0 && position < job.indexOf(`name: "${suite.name}"`));
  }
  assert.equal(job.match(/name: "Production build"/g)?.length, 1);
  assert.ok(
    journeys.includes("../.github/scripts/lifecycle-browser-ci.test.mjs"),
  );
  const upload = job
    .split(`if: "failure() && steps.${suite.id}.outcome == 'failure'"`)[1]
    ?.split("\n      -")[0];
  assert.ok(upload?.includes('uses: "actions/upload-artifact@'));
  assert.ok(upload?.includes(`path: "\${{ runner.temp }}/${suite.directory}"`));
  assert.match(upload, /retention-days: 1/);
  assert.deepEqual(
    configFiles(config),
    suite.files.map((file) => `${file}.check.ts`),
  );
  verifyConfig(config, suite.evidence);
}

for (const suite of suites) {
  const config = readFileSync(
    new URL(`../../web/e2e/${suite.config}.config.ts`, import.meta.url),
    "utf8",
  );
  test(`Web runs every ${suite.config} case using the existing build and an owned preview`, () =>
    verify(workflow, config, suite));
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

const lifecycleConfig = readFileSync(
  new URL("../../web/e2e/resource-lifecycle.config.ts", import.meta.url),
  "utf8",
);
const regressions = readFileSync(
  new URL("../workflows/ci-web-regressions.yml", import.meta.url),
  "utf8",
);

/** The lifecycle suite runs as shards. Each selected spec file belongs to exactly one of them. */
function verifyLifecycleShards(regressions, config) {
  verifyConfig(config, "CMA_LIFECYCLE_EVIDENCE_DIR");
  assert.doesNotMatch(config, /\b(?:testIgnore|grep|grepInvert|shard|repeatEach)\b|\.\.\./);
  const rows = regressions
    .split(/^ {10}- shard: /m)
    .slice(1)
    .map((row) => row.split(/\n {0,9}\S/)[0])
    .filter((row) => /^ {12}config: resource-lifecycle$/m.test(row));
  const files = rows.flatMap((row) => {
    const [shard, ...settings] = row.trimEnd().split("\n");
    const fields = Object.fromEntries(settings.map((line) => line.trim().split(": ")));
    assert.deepEqual(Object.keys(fields), ["config", "project", "specs"]);
    assert.equal(fields.project, "chromium");
    const specs = fields.specs.split(",").map((file) => `${file}.check.ts`);
    const registered = [...browserShardCases(shard).required.keys()].map((key) =>
      JSON.parse(key)[2].replace("e2e/", ""),
    );
    assert.deepEqual([...new Set(registered)].sort(), [...specs].sort(), `${shard} runs other specs`);
    return specs;
  });
  assert.deepEqual(files.sort(), configFiles(config).sort());
}

test("the lifecycle shards run every selected spec file once", () => {
  verifyLifecycleShards(regressions, lifecycleConfig);
  assert.doesNotMatch(workflow, /resource-lifecycle\.config/);
});
test("lifecycle shards cannot omit, repeat, filter or mask cases", () => {
  for (const [from, to] of [
    ["specs: agent-stop-deletion,", "specs: "],
    ["specs: dialog-focus,", "specs: agent-stop-deletion,dialog-focus,"],
    ["- shard: lifecycle-status\n", "- shard: lifecycle-status\n            focus: subset\n"],
  ]) {
    const changed = regressions.replace(from, to);
    assert.notEqual(changed, regressions);
    assert.throws(() => verifyLifecycleShards(changed, lifecycleConfig));
  }
  for (const [from, to] of [
    ["'files-batch-status.check.ts',", ""],
    ["testMatch: [", "testMatch: ['extra.check.ts',"],
    ["workers: 1", "workers: 4"],
    ["retries: 0", "retries: 1"],
    ["retries: 0", "retries: 0, grep: /subset/"],
    ["reuseExistingServer: false", "reuseExistingServer: true"],
    ["trace: 'retain-on-failure'", "trace: 'off'"],
  ]) {
    const changed = lifecycleConfig.replace(from, to);
    assert.notEqual(changed, lifecycleConfig);
    assert.throws(() => verifyLifecycleShards(regressions, changed));
  }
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
const desktopCommand = (part) =>
  `npx playwright test --config e2e/desktop-conversation.config.ts --shard=${part}/2 --global-timeout=285000`;
const keyboardFiles = [
  "command-search-selection.check.ts",
  "gateway-docs-fragment.check.ts",
];

function verifyDesktopKeyboard(workflow, config) {
  for (const part of [1, 2]) {
    const name = `Desktop and conversation browser layout (${part}/2)`;
    const job = jobRunning(workflow, name);
    const step = job.split(`name: "${name}"`)[1]?.split("\n      -")[0];
    assert.equal(step?.match(/^\s*run: "([^"\n]+)"\s*$/m)?.[1], desktopCommand(part));
    assert.deepEqual(step.match(/\bif:.*/g), [`if: "!cancelled() && steps.browser_install.outcome == 'success'"`]);
    assert.doesNotMatch(step, /continue-on-error/);
    const build = job.indexOf('name: "Production build"');
    assert.ok(build >= 0 && build < job.indexOf(desktopCommand(part)));
  }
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
  verifyDesktopKeyboard(journeys, desktopConfig));
test("shell keyboard regressions cannot be omitted or filtered", () => {
  for (const file of keyboardFiles)
    assert.throws(() =>
      verifyDesktopKeyboard(journeys, desktopConfig.replace(`'${file}'`, "'other.check.ts'")),
    );
  for (const replacement of ["true", desktopCommand(1), `${desktopCommand(2)} --grep subset`])
    assert.throws(() =>
      verifyDesktopKeyboard(journeys.replace(desktopCommand(2), replacement), desktopConfig),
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
