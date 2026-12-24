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
const agentInvocation =
  "node node_modules/playwright/cli.js test --config e2e/agent-v2.config.ts";
const usageInvocation = "npx playwright test --config e2e/usage.config.ts";
const measuredUsage =
  usageInvocation + " account-usage.check.ts operations-usage.check.ts --global-timeout=285000";
const limit = " --global-timeout=465000";
const parts = [
  ["agent_v2", "first"],
  ["agent_v2_second", "second"],
  ["agent_v2_third", "third"],
  ["agent_v2_fourth", "fourth"],
];
const afterSetup = "!cancelled() && steps.browser_install.outcome == 'success'";
const agentEvidence = "${{ runner.temp }}/cma-agent-v2";

function verify(workflow, suite) {
  const job = jobWith(
    workflow,
    (step) => step.id === "agent_v2",
    "the Agent v2 browser suite",
  );
  const steps = job.steps;
  const agent = steps.filter((step) => step.run?.includes(agentInvocation));
  const usage = steps.filter((step) => step.run?.startsWith(usageInvocation));
  const measured = usage.pop();
  assert.deepEqual(
    agent.map((step) => step.id),
    parts.map(([id]) => id),
  );
  assert.equal(usage.length, 2);
  assert.equal(measured?.run, measuredUsage);
  assert.equal(measured.env.CMA_E2E_MEASURED_USAGE, "true");
  assert.equal(measured["timeout-minutes"], 5);

  const install = steps.findIndex(
    (step) => step.name === "Install pinned local browser",
  );
  assert.ok(install >= 0 && install < steps.indexOf(agent[0]));
  assert.equal(steps[install].id, "browser_install");
  assert.match(steps[install].run, /node scripts\/ci-pinned-browser\.mjs chromium --install/);
  assert.equal(job["continue-on-error"], undefined);
  const previewPorts = agent.map((step) => {
    const url = step.env.CMA_AGENT_V2_PREVIEW_URL;
    assert.match(url, /^http:\/\/127\.0\.0\.1:[1-9]\d{3,4}$/, "Each Agent v2 shard needs a loopback preview URL");
    return new URL(url).port;
  });
  assert.equal(new Set(previewPorts).size, agent.length, "Agent v2 shards need independent preview ports");
  for (const [index, step] of agent.entries()) {
    const commands = step.run.trim().split("\n");
    if (index === 0) {
      assert.deepEqual(commands.splice(0, 2), [
        "node -e 'console.log(\"Agent v2 browser:\", process.env.CMA_E2E_BROWSER_PATH)'",
        '"$CMA_E2E_BROWSER_PATH" --version',
      ]);
    }
    assert.deepEqual(commands, [
      agentInvocation + " --shard=" + (index + 1) + "/" + parts.length + limit,
    ]);
    assert.equal(step.env.CMA_AGENT_V2_OUTPUT_DIR, agentEvidence + "/" + parts[index][1]);
  }
  for (const [index, step] of usage.entries()) {
    assert.equal(step.run, usageInvocation + " --shard=" + (index + 1) + "/2" + limit);
    assert.equal(step.env?.CMA_E2E_BROWSER_PATH, undefined);
  }
  for (const step of [...agent, ...usage]) {
    assert.equal(step["timeout-minutes"], 8);
  }
  // A failed or slow suite must not hide the suites after it.
  for (const step of steps.slice(install + 1).filter((step) => step.run)) {
    assert.equal(step.if, afterSetup);
    assert.equal(step["continue-on-error"], undefined);
  }
  const evidence = steps.find(
    (step) => step.name === "Agent v2 failure evidence",
  );
  assert.ok(steps.indexOf(evidence) > steps.indexOf(agent.at(-1)));
  assert.equal(
    evidence.if,
    `failure() && (${parts.map(([id]) => `steps.${id}.outcome == 'failure'`).join(" || ")})`,
  );
  assert.equal(evidence.with.path, agentEvidence);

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

test("Web runs every local Agent v2 and Usage shard with independent deadlines", () => {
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

test("omitting, duplicating or filtering a shard fails the contract", () => {
  for (const [from, to] of [
    [agentInvocation + " --shard=2/4", "true"],
    [agentInvocation + " --shard=2/4", agentInvocation + " --shard=1/4"],
    [agentInvocation + " --shard=4/4" + limit, agentInvocation + " --shard=4/4"],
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
test("a failed first shard cannot skip coverage, hide failure or overwrite evidence", () => {
  for (const mutate of [
    (s) => delete s.find((step) => step.id === "agent_v2_second").if,
    (s) => delete s.find((step) => step.name === "Document clipboard round-trip checks").if,
    (s) =>
      (s.find((step) => step.id === "agent_v2")["continue-on-error"] = true),
    (s) =>
      (s.find((step) => step.id === "agent_v2_second").env = s.find(
        (step) => step.id === "agent_v2",
      ).env),
  ]) {
    const copy = structuredClone(workflow);
    mutate(copy.jobs["web-conversation"].steps);
    assert.throws(() => verify(copy, config));
  }
});
test("a leaked first preview cannot claim the next Agent v2 shard's port", () => {
  const copy = structuredClone(workflow);
  const [first, second] = copy.jobs["web-conversation"].steps.filter((step) =>
    ["agent_v2", "agent_v2_second"].includes(step.id),
  );
  second.env.CMA_AGENT_V2_PREVIEW_URL = first.env.CMA_AGENT_V2_PREVIEW_URL;
  assert.throws(() => verify(copy, config), /independent preview ports/);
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
