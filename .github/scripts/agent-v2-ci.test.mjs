import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { createRequire } from "node:module";
import test from "node:test";
import { jobWith } from "./ci-web-jobs.mjs";

const require = createRequire(
  new URL("../../web/package.json", import.meta.url),
);
const yaml = require("js-yaml");
const workflowText = readFileSync(
  new URL("../workflows/ci-web.yml", import.meta.url),
  "utf8",
);
const workflow = yaml.load(workflowText);
const config = readFileSync(
  new URL("../../web/e2e/agent-v2.config.ts", import.meta.url),
  "utf8",
);
const usageInvocation = "npx playwright test --config e2e/usage.config.ts";
const measuredUsage =
  usageInvocation + " account-usage.check.ts operations-usage.check.ts";
const afterSetup = "!cancelled() && steps.browser_install.outcome == 'success'";

function verify(workflow, suite) {
  const job = jobWith(
    workflow,
    (step) => step.run === measuredUsage,
    "the Usage browser suite",
  );
  const steps = job.steps;
  const usage = steps.filter((step) => step.run?.startsWith(usageInvocation));
  const measured = usage.pop();
  assert.equal(usage.length, 2);
  assert.equal(measured?.run, measuredUsage);
  assert.equal(measured.env.CMA_E2E_MEASURED_USAGE, "true");
  assert.equal(measured["timeout-minutes"], 5);

  const install = steps.findIndex((step) => step.id === "browser_install");
  assert.ok(install >= 0 && install < steps.indexOf(usage[0]));
  assert.match(steps[install].run, /node scripts\/ci-pinned-browser\.mjs chromium --install/);
  assert.equal(job["continue-on-error"], undefined);
  for (const [index, step] of usage.entries()) {
    assert.equal(step.run, usageInvocation + " --shard=" + (index + 1) + "/2");
    assert.equal(step.env?.CMA_E2E_BROWSER_PATH, undefined);
    assert.equal(step["timeout-minutes"], 8);
  }
  for (const step of [...usage, measured]) {
    assert.equal(step.if, afterSetup);
    assert.equal(step["continue-on-error"], undefined);
  }

  const matches = suite.match(/testMatch:\s*\[([^\]]*)\]/)?.[1];
  for (const file of [
    "agent-v2.check.ts",
    "agent-draft-identity-refresh.check.ts",
    "agent-v2-queued.check.ts",
    "agent-v2-queued-edit.check.ts",
    "agent-v2-composer.check.ts",
    "agent-terminal-recovery.check.ts",
    "agent-tree-keyboard.check.ts",
    "assistant-avatar.check.ts",
    "file-create-form.check.ts",
    "agent-computer-close-focus.check.ts",
    "migration/s2b-10d.check.ts",
  ])
    assert.ok(
      matches?.includes("'" + file + "'"),
      "LOCAL selection must retain " + file,
    );
  for (const contract of [
    /workers: 1/,
    /retries: 0/,
    /process\.env\.CMA_AGENT_V2_PREVIEW_URL/,
    /const port = Number\(preview\.port\)/,
    /reuseExistingServer: false/,
    /--host 127\.0\.0\.1/,
    /--strictPort/,
    /trace: 'retain-on-failure'/,
    /screenshot: 'only-on-failure'/,
  ])
    assert.match(suite, contract);
}

test("Web retains the local Agent v2 test selection and runs both Usage shards", () => {
  verify(workflow, config);
  assert.match(
    readFileSync(new URL("../workflows/ci-web-journeys.yml", import.meta.url), "utf8"),
    /node --test \.\.\/\.github\/scripts\/agent-v2-ci\.test\.mjs/,
  );
});

function verifyUsageAccessibility(usageConfig) {
  const matches = usageConfig.match(/testMatch:\s*\[([^\]]*)\]/)?.[1] ?? "";
  assert.match(matches, /'operations-activity-sandbox-a11y\.check\.ts'/);
  assert.match(matches, /'usage-inventory-sort\.check\.ts'/);
  assert.match(matches, /'operations-activity-refresh\.check\.ts'/);
  assert.match(matches, /'binding-holds\.check\.ts'/);
  assert.match(matches, /'account-deletion-scope\.check\.ts'/);
  assert.match(matches, /'account-export-pagination\.check\.ts'/);
}

test("Usage shards include Activity, inventory sort and account accessibility checks", () => {
  const usageConfig = readFileSync(
    new URL("../../web/e2e/usage.config.ts", import.meta.url),
    "utf8",
  );
  verifyUsageAccessibility(usageConfig);
  for (const check of ["account-deletion-scope", "account-export-pagination"])
    assert.throws(() =>
      verifyUsageAccessibility(usageConfig.replace(`'${check}.check.ts',`, "")),
    );
});

test("ESLint guards the action handle on a migrated refresh", async () => {
  const { ESLint } = require("eslint");
  const cwd = new URL("../../web/", import.meta.url);
  const filePath = "src/operator/BindingHolds.tsx";
  const eslint = new ESLint({ cwd: decodeURIComponent(cwd.pathname) });
  const source = readFileSync(new URL(filePath, cwd), "utf8");
  const anchor = "</ActionButton>";
  assert.equal(source.split(anchor).length, 2);
  const addControl = (control) => source.replace(anchor, anchor + control);
  const guard = "ui-contracts/require-action-handle";
  for (const [changed, expected] of [
    [source, []],
    [source.replaceAll("ActionButton", "Button"), ["missing"]],
    [source.replace("action={refreshAction}", ""), ["missing", "handle"]],
    [
      addControl(
        "<button type='button' {...{ onClick: () => void refresh(true) }} />",
      ),
      ["bypass"],
    ],
    [
      addControl(
        "{[1].map(key => <button type='button' key={key} onClick={() => void refresh(true)} />)}",
      ),
      ["bypass"],
    ],
    [
      addControl(
        "<button type='button' onClick={async () => { await Promise.resolve(); }} />",
      ),
      [],
    ],
  ]) {
    const [result] = await eslint.lintText(changed, { filePath });
    assert.equal(result.fatalErrorCount, 0);
    assert.deepEqual(
      result.messages
        .filter((message) => message.ruleId === guard)
        .map((message) => message.messageId),
      expected,
    );
  }
});

test("omitting or filtering Usage or dropping an Agent v2 case family fails the contract", () => {
  for (const [from, to] of [
    [
      usageInvocation + " --shard=1/2",
      usageInvocation + " --shard=1/2 --grep subset",
    ],
    [measuredUsage, usageInvocation],
  ])
    assert.throws(() =>
      verify(yaml.load(workflowText.replace(from, to)), config),
    );
  assert.throws(() => verify(workflow, config.replace("'agent-tree-keyboard.check.ts',", "")));
});
test("Usage shards cannot be skipped after another test fails or mask their own failure", () => {
  for (const mutate of [
    (step) => delete step.if,
    (step) => (step["continue-on-error"] = true),
  ]) {
    const copy = structuredClone(workflow);
    mutate(copy.jobs["web-conversation"].steps.find(
      (step) => step.run === usageInvocation + " --shard=1/2",
    ));
    assert.throws(() => verify(copy, config));
  }
});
test("omitting a test family, retrying or reusing another preview fails the contract", () => {
  for (const [from, to] of [
    ["'agent-v2-queued.check.ts'", "'other.check.ts'"],
    ["'assistant-avatar.check.ts'", "'other.check.ts'"],
    ["'file-create-form.check.ts'", "'other.check.ts'"],
    ["'agent-computer-close-focus.check.ts'", "'other.check.ts'"],
    ["'migration/s2b-10d.check.ts'", "'other.check.ts'"],
    ["retries: 0", "retries: 1"],
    ["reuseExistingServer: false", "reuseExistingServer: true"],
  ])
    assert.throws(() => verify(workflow, config.replace(from, to)));
});
