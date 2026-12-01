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
  usageInvocation + " account-usage.check.ts operations-usage.check.ts";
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
  assert.equal(agent.length, 2);
  assert.equal(usage.length, 2);
  assert.equal(measured?.run, measuredUsage);
  assert.equal(measured.env.CMA_E2E_MEASURED_USAGE, "true");
  assert.equal(measured["timeout-minutes"], 5);

  const install = steps.findIndex(
    (step) => step.name === "Install pinned local browser",
  );
  assert.ok(install >= 0 && install < steps.indexOf(agent[0]));
  assert.equal(steps[install].id, "browser_install");
  assert.equal(job["continue-on-error"], undefined);
  for (const [index, step] of agent.entries()) {
    const commands = step.run.trim().split("\n");
    if (index === 0) {
      assert.deepEqual(commands.splice(0, 2), [
        "node -e 'console.log(\"Agent v2 browser:\", process.env.CMA_E2E_BROWSER_PATH)'",
        '"$CMA_E2E_BROWSER_PATH" --version',
      ]);
    }
    assert.deepEqual(commands, [
      agentInvocation + " --shard=" + (index + 1) + "/2",
    ]);
    assert.equal(
      step.env.CMA_AGENT_V2_OUTPUT_DIR,
      agentEvidence + (index === 0 ? "/first" : "/second"),
    );
  }
  for (const [index, step] of usage.entries()) {
    assert.equal(step.run, usageInvocation + " --shard=" + (index + 1) + "/2");
    assert.equal(step.env.CMA_E2E_BROWSER_PATH, "/usr/bin/google-chrome");
  }
  for (const step of [...agent, ...usage]) {
    assert.equal(step["timeout-minutes"], 8);
  }
  assert.equal(agent[0].if, undefined);
  for (const step of [agent[1], ...usage, measured]) {
    assert.equal(step.if, afterSetup);
  }
  for (const step of [...agent, ...usage, measured]) {
    assert.equal(step["continue-on-error"], undefined);
  }
  const evidence = steps.find(
    (step) => step.name === "Agent v2 failure evidence",
  );
  assert.ok(steps.indexOf(evidence) > steps.indexOf(agent[1]));
  assert.equal(
    evidence.if,
    "failure() && (steps.agent_v2.outcome == 'failure' || steps.agent_v2_second.outcome == 'failure')",
  );
  assert.equal(evidence.with.path, agentEvidence);
  assert.equal(agent[0].id, "agent_v2");
  assert.equal(agent[1].id, "agent_v2_second");

  const matches = suite.match(/testMatch:\s*\[([^\]]*)\]/)?.[1];
  for (const file of [
    "agent-v2.check.ts",
    "agent-draft-identity-refresh.check.ts",
    "agent-v2-queued.check.ts",
    "agent-v2-queued-edit.check.ts",
    "agent-v2-composer.check.ts",
    "agent-terminal-recovery.check.ts",
    "agent-computer-close-focus.check.ts",
  ])
    assert.ok(
      matches?.includes("'" + file + "'"),
      "LOCAL selection must retain " + file,
    );
  for (const contract of [
    /workers: 1/,
    /retries: 0/,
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
    workflowText,
    /node --test \.\.\/\.github\/scripts\/agent-v2-ci\.test\.mjs/,
  );
});

test("Usage shards include the Activity and inventory sort accessibility matrices", () => {
  const usageConfig = readFileSync(
    new URL("../../web/e2e/usage.config.ts", import.meta.url),
    "utf8",
  );
  const matches = usageConfig.match(/testMatch:\s*\[([^\]]*)\]/)?.[1] ?? "";
  assert.match(matches, /'operations-activity-sandbox-a11y\.check\.ts'/);
  assert.match(matches, /'usage-inventory-sort\.check\.ts'/);
  assert.match(matches, /'operations-activity-refresh\.check\.ts'/);
  assert.match(matches, /'binding-holds\.check\.ts'/);
});

test("Migrated async refresh contracts are registered in their Usage browser suite", () => {
  const web = new URL("../../web/", import.meta.url);
  const inventory = JSON.parse(
    readFileSync(new URL("scripts/ui-contract-inventory.json", web), "utf8"),
  );
  const registered = inventory.filter(
    ({ primitive, status }) => primitive === "useAsyncAction" && status === "migrated",
  );
  assert(registered.some(({ issue }) => issue === 4930));
  assert(registered.some(({ issue }) => issue === 5174));
  const suite = readFileSync(new URL("e2e/usage.config.ts", web), "utf8");
  const matches = suite.match(/testMatch:\s*\[([^\]]*)\]/)?.[1] ?? "";
  for (const { source, browserSpec, scenario } of registered) {
    assert(readFileSync(new URL(source, web), "utf8").includes("<ActionButton"));
    assert(matches.includes(`'${browserSpec}'`));
    const spec = readFileSync(new URL(`e2e/${browserSpec}`, web), "utf8");
    assert(spec.includes(scenario));
  }
});

test("ESLint rejects a local button and a missing action handle on a migrated refresh", async () => {
  const { ESLint } = require("eslint");
  const cwd = new URL("../../web/", import.meta.url);
  const filePath = "src/operator/BindingHolds.tsx";
  const eslint = new ESLint({ cwd: decodeURIComponent(cwd.pathname) });
  const source = readFileSync(new URL(filePath, cwd), "utf8");
  const [valid] = await eslint.lintText(source, { filePath });
  assert.equal(valid.errorCount, 0);
  for (const [changed, messageId] of [
    [source.replaceAll("ActionButton", "Button"), "bypass"],
    [source.replace("action={refreshAction}", ""), "missing"],
  ]) {
    const [result] = await eslint.lintText(changed, { filePath });
    assert(
      result.messages.some(
        (message) =>
          message.ruleId === "cma/require-action-handle" &&
          message.messageId === messageId,
      ),
    );
  }
});

test("omitting, duplicating or filtering a shard fails the contract", () => {
  for (const [from, to] of [
    [agentInvocation + " --shard=2/2", "true"],
    [agentInvocation + " --shard=2/2", agentInvocation + " --shard=1/2"],
    [
      usageInvocation + " --shard=1/2",
      usageInvocation + " --shard=1/2 --grep subset",
    ],
    [measuredUsage, usageInvocation],
  ])
    assert.throws(() =>
      verify(yaml.load(workflowText.replace(from, to)), config),
    );
});
test("a failed first shard cannot skip coverage, hide failure or overwrite evidence", () => {
  for (const mutate of [
    (s) => delete s.find((step) => step.id === "agent_v2_second").if,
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
test("omitting a test family, retrying or reusing another preview fails the contract", () => {
  for (const [from, to] of [
    ["'agent-v2-queued.check.ts'", "'other.check.ts'"],
    ["'agent-computer-close-focus.check.ts'", "'other.check.ts'"],
    ["retries: 0", "retries: 1"],
    ["reuseExistingServer: false", "reuseExistingServer: true"],
  ])
    assert.throws(() => verify(workflow, config.replace(from, to)));
});
