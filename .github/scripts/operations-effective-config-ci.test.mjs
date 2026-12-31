import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import test from "node:test";
import { jobRunning } from "./ci-web-jobs.mjs";

const workflow = readFileSync(new URL("../workflows/ci-web.yml", import.meta.url), "utf8");
const journeys = readFileSync(new URL("../workflows/ci-web-journeys.yml", import.meta.url), "utf8");
const config = readFileSync(new URL("../../web/e2e/operations-a11y-copy.config.ts", import.meta.url), "utf8");
const matrix = readFileSync(new URL("../../web/e2e/operations-a11y-matrix.ts", import.meta.url), "utf8");
const invocation = 'run: "npx playwright test --config e2e/operations-a11y-copy.config.ts --global-timeout=285000"';
const suite = "'operations-effective-config.check.ts'";
const stepName = "Operations accessibility browser checks";

function verify(workflowText, configText, matrixText) {
  const job = jobRunning(workflowText, stepName);
  const step = job.split('name: "' + stepName + '"\n')[1].split("\n      -")[0];
  assert.ok(step.includes(invocation));
  assert.doesNotMatch(step, /continue-on-error/);
  assert.match(journeys, /node --test [^\n]*operations-effective-config-ci\.test\.mjs/);
  assert.ok(configText.match(/testMatch:\s*\[([^\]]*)\]/)?.[1].includes(suite));
  assert.match(matrixText, /\[390, 1600\]/);
  assert.match(matrixText, /\['light', 'dark'\]/);
}

test("Web runs effective configuration browser checks for both widths and themes", () =>
  verify(workflow, config, matrix));

test("dropping or filtering the suite or reducing its matrix fails the guard", () => {
  assert.throws(() => verify(workflow, config.replace(suite, ""), matrix));
  assert.throws(() =>
    verify(workflow.replace(invocation, invocation.replace(/"$/, ' --grep other"')), config, matrix),
  );
  assert.throws(() => verify(workflow, config, matrix.replace("[390, 1600]", "[390]")));
});
