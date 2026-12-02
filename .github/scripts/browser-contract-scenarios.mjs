import assert from "node:assert/strict";
import { execFileSync } from "node:child_process";
import { mkdtempSync, readFileSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { fileURLToPath } from "node:url";

const web = fileURLToPath(new URL("../../web/", import.meta.url));

function specsIn(suite) {
  return [...suite.specs, ...(suite.suites ?? []).flatMap(specsIn)];
}

export function verifyBrowserScenarios(report, { file, project, titles }, listOnly) {
  assert.deepEqual(report.errors, [], "Playwright collection or runner errors");
  // Playwright sets each spec's location to the shared registration helper.
  // The top-level suite records the file that actually registered the case.
  const cases = report.suites.flatMap((suite) =>
    specsIn(suite).flatMap(({ title, tests }) =>
      tests.map((test) => ({ file: suite.file, title, test })),
    ),
  );
  assert.deepEqual(
    cases.map((entry) => entry.title).sort(),
    [...titles].sort(),
    "Playwright must collect the complete scenario matrix",
  );
  for (const entry of cases) {
    assert.equal(entry.file, file, `Unexpected source for ${entry.title}`);
    assert.equal(entry.test.projectName, project, `Unexpected project for ${entry.title}`);
    assert.equal(entry.test.expectedStatus, "passed", `Expected to run ${entry.title}`);
    if (!listOnly) {
      assert.deepEqual(
        entry.test.results.map(({ status }) => status),
        ["passed"],
        `Expected one successful execution of ${entry.title}`,
      );
    }
  }
}

export function runBrowserScenarios(contract, listOnly) {
  const scratch = mkdtempSync(join(tmpdir(), "cma-browser-scenarios-"));
  const reportPath = join(scratch, "report.json");
  try {
    execFileSync(
      process.execPath,
      [
        "node_modules/playwright/cli.js",
        "test",
        "--config",
        contract.config,
        "--project",
        contract.project,
        "--reporter=list,json",
        ...(listOnly ? ["--list"] : []),
      ],
      {
        cwd: web,
        env: { ...process.env, PLAYWRIGHT_JSON_OUTPUT_FILE: reportPath },
        stdio: "inherit",
      },
    );
    verifyBrowserScenarios(JSON.parse(readFileSync(reportPath, "utf8")), contract, listOnly);
  } finally {
    rmSync(scratch, { recursive: true });
  }
}
