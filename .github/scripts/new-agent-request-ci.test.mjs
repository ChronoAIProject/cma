import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { createRequire } from "node:module";
import test from "node:test";
import { jobWith } from "./ci-web-jobs.mjs";

const require = createRequire(
  new URL("../../web/package.json", import.meta.url),
);
const yaml = require("js-yaml");
const workflow = readFileSync(
  new URL("../workflows/ci-web.yml", import.meta.url),
  "utf8",
);
const config = readFileSync(
  new URL("../../web/e2e/new-agent-request.config.ts", import.meta.url),
  "utf8",
);
const invocation =
  "node node_modules/playwright/cli.js test --config e2e/new-agent-request.config.ts";
const evidencePath = "${{ runner.temp }}/cma-new-agent-request";
const limit = " --global-timeout=285000";
const afterSetup = "!cancelled() && steps.browser_install.outcome == 'success'";
const onShardFailure =
  "failure() && (steps.new_agent_request.outcome == 'failure' || steps.new_agent_request_second.outcome == 'failure')";

function verify(workflow, suite) {
  const job = jobWith(
    yaml.load(workflow),
    (step) => step.id === "new_agent_request",
    "the New Agent request browser suite",
  );
  const steps = job.steps;
  const shards = steps.filter((step) => step.run?.includes(invocation));
  assert.deepEqual(
    shards.map((step) => step.run),
    [invocation + " --shard=1/2" + limit, invocation + " --shard=2/2" + limit],
  );
  const [first, second] = shards;
  assert.equal(first.id, "new_agent_request");
  assert.equal(second.id, "new_agent_request_second");
  const browser = steps.findIndex((step) => step.id === "browser_install");
  assert.ok(browser >= 0 && browser < steps.indexOf(first));
  assert.equal(job["continue-on-error"], undefined);
  for (const step of shards) {
    assert.equal(step["continue-on-error"], undefined);
    assert.equal(step["timeout-minutes"], 5);
    assert.equal(step.if, afterSetup);
  }
  assert.equal(
    first.env.CMA_NEW_AGENT_REQUEST_EVIDENCE_DIR,
    evidencePath + "/first",
  );
  assert.equal(
    second.env.CMA_NEW_AGENT_REQUEST_EVIDENCE_DIR,
    evidencePath + "/second",
  );
  const evidence = steps.find(
    (step) => step.name === "New agent request failure evidence",
  );
  assert.ok(steps.indexOf(evidence) > steps.indexOf(second));
  assert.equal(evidence.if, onShardFailure);
  assert.match(evidence.uses, /^actions\/upload-artifact@/);
  assert.equal(evidence.with.path, evidencePath);
  for (const contract of [
    /testMatch:\s*\[\s*'new-agent-request\.check\.ts',\s*'task-draft-ownership\.check\.ts',\s*'task-templates\.check\.ts',\s*'public-journeys\.check\.ts',\s*'trigger-publisher-fields\.check\.ts',\s*'trigger-mobile-picker\.check\.ts',\s*'trigger-source-review\.check\.ts',\s*'home-simplification\.check\.ts',\s*'preparation-simplification\.check\.ts',\s*'preparation-geometry\.check\.ts',\s*'agent-opening-toolbar\.check\.ts',\s*'contextual-preparation-draft\.check\.ts',\s*'preparation-route-transition\.check\.ts',\s*'preparation-timeline\.check\.ts',\s*'workspace-agent-creation\.check\.ts',\s*'repository-ref-guidance\.check\.ts',?\s*\]/,
    /projects: browserProjects\(\)/,
    /workers: 1/,
    /retries: 0/,
    /headless: true/,
    /forbidOnly: true/,
    /reuseExistingServer: false/,
    /--strictPort/,
    /trace: 'retain-on-failure'/,
    /screenshot: 'only-on-failure'/,
  ])
    assert.match(suite, contract);
}

test("CI runs the complete New agent request suite with owned preview and failure evidence", () =>
  verify(workflow, config));
test("missing, repeated or filtered shards and changed step bounds fail the contract", () => {
  for (const [from, to] of [
    [invocation + " --shard=1/2", ""],
    [invocation + " --shard=2/2", invocation + " --shard=1/2"],
    [invocation + " --shard=2/2", invocation + " --shard=2/2 --grep active"],
    [
      "id: new_agent_request_second\n",
      "id: new_agent_request_second\n        continue-on-error: true\n",
    ],
    [
      "id: new_agent_request_second\n        if: *web_lifecycle_ready",
      "id: new_agent_request_second\n        if: success()",
    ],
    [invocation + " --shard=2/2" + limit, invocation + " --shard=2/2"],
    [
      onShardFailure,
      "failure() && steps.new_agent_request.outcome == 'failure'",
    ],
    ['/cma-new-agent-request/second"', '/cma-new-agent-request/first"'],
    [
      'CMA_NEW_AGENT_REQUEST_EVIDENCE_DIR: "' + evidencePath + '/first"',
      'CMA_NEW_AGENT_REQUEST_EVIDENCE_DIR: "' + evidencePath + '/second"',
    ],
    [
      "timeout-minutes: 5\n        env:\n          CMA_NEW_AGENT_REQUEST_EVIDENCE_DIR",
      "timeout-minutes: 6\n        env:\n          CMA_NEW_AGENT_REQUEST_EVIDENCE_DIR",
    ],
  ]) {
    assert.ok(
      workflow.includes(from),
      `Missing workflow mutation target: ${from}`,
    );
    assert.throws(() => verify(workflow.replace(from, to), config));
  }
});

test("retries, headed browsers and reused previews fail the contract", () => {
  for (const [from, to] of [
    ["'task-templates.check.ts'", "'other.check.ts'"],
    ["'public-journeys.check.ts'", "'other.check.ts'"],
    ["'home-simplification.check.ts'", "'other.check.ts'"],
    ["'preparation-simplification.check.ts'", "'other.check.ts'"],
    ["retries: 0", "retries: 1"],
    ["headless: true", "headless: false"],
    ["reuseExistingServer: false", "reuseExistingServer: true"],
  ])
    assert.throws(() => verify(workflow, config.replace(from, to)));
});

for (const file of [
  "new-agent-request.check.ts",
  "task-draft-ownership.check.ts",
  "task-templates.check.ts",
  "public-journeys.check.ts",
  "trigger-publisher-fields.check.ts",
  "trigger-mobile-picker.check.ts",
  "trigger-source-review.check.ts",
  "home-simplification.check.ts",
  "preparation-simplification.check.ts",
  "preparation-geometry.check.ts",
  "agent-opening-toolbar.check.ts",
  "contextual-preparation-draft.check.ts",
  "preparation-route-transition.check.ts",
  "preparation-timeline.check.ts",
  "workspace-agent-creation.check.ts",
  "repository-ref-guidance.check.ts",
]) {
  test(`omitting or replacing ${file} fails the complete-suite contract`, () => {
    assert.throws(() => verify(workflow, config.replace(`'${file}',`, "")));
    assert.throws(() =>
      verify(workflow, config.replace(`'${file}'`, "'other.check.ts'")),
    );
  });
}
