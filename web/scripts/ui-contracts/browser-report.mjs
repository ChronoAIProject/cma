import assert from 'node:assert/strict';
import { relative, resolve } from 'node:path';
import { stripVTControlCharacters } from 'node:util';
import { browserCoordinates } from './inventory.mjs';

export function verifyAttempt(test, description) {
  assert.equal(test.results.length, 1, `Expected a single attempt for ${description}`);
  assert.equal(test.results[0].status, 'passed', `Contract failed ${description}`);
}

/** Every reported case with its registered coordinate. */
function* reportedCases(report, { root, config }) {
  function* cases(suite, file, groups) {
    for (const spec of suite.specs ?? []) {
      const title = [...groups, spec.title].join(' ');
      for (const test of spec.tests)
        yield { key: JSON.stringify([config, test.projectName, file, title]), title, test };
    }
    for (const group of suite.suites ?? []) yield* cases(group, file, [...groups, group.title]);
  }
  for (const suite of report.suites) {
    // Playwright attributes helper-generated specs to their declaration line.
    // The containing file suite carries the actual test file selected by the runner.
    const file = relative(root, resolve(report.config.rootDir, suite.file)).replaceAll('\\', '/');
    yield* cases(suite, file, []);
  }
}

const finished = ['passed', 'failed', 'timedOut'];

/** The start of the first error: what was expected and what the page showed. */
const reason = (results) =>
  stripVTControlCharacters(results.flatMap(({ errors = [] }) => errors)[0]?.message ?? '')
    .split('\n')
    .filter((line) => line.trim())
    .slice(0, 12)
    .map((line) => `    ${line}`);

/** Say what a failed run leaves open: the cases that failed, and those that never finished. */
export function describeFailedRun(report, { root, config, expected }) {
  const open = new Set(expected.keys());
  const failed = [];
  for (const { key, title, test } of reportedCases(report, { root, config })) {
    const statuses = test.results.map((result) => result.status);
    if (statuses.some((status) => finished.includes(status))) open.delete(key);
    if (statuses.some((status) => ['failed', 'timedOut'].includes(status)))
      failed.push(`  failed: ${title}`, ...reason(test.results));
  }
  const files = new Map();
  for (const key of open) {
    const [, , file] = JSON.parse(key);
    files.set(file, (files.get(file) ?? 0) + 1);
  }
  return [
    `${open.size} of ${expected.size} registered cases did not run to the end`,
    ...[...files].map(([file, count]) => `  not run: ${file} (${count})`),
    // A server that does not start stops the run before its first case.
    ...(report.errors.length ? ['  the run itself failed:', ...reason([report])] : []),
    ...failed,
  ].join('\n');
}

export function verifyBrowserReport(
  report,
  { root, config, run = false, data, expected = browserCoordinates(config, data), exact = false },
) {
  assert.equal(report.config.configFile, resolve(root, config), 'Wrong browser config');
  const workers = config === 'e2e/ui-primitives.config.ts' ? 2 : 1;
  assert.equal(report.config.workers, workers, `Unexpected browser worker count for ${config}`);
  assert.equal(report.config.forbidOnly, true, 'Forbid focused browser tests');
  for (const project of report.config.projects) {
    assert.equal(project.retries, 0, `Retries enabled for ${project.name}`);
    assert.equal(project.repeatEach, 1, `Repeated project ${project.name}`);
  }
  assert.deepEqual(report.errors, [], 'Browser runner reported errors');
  assert.ok(expected.size, `No registered browser cases for ${config}`);
  const found = new Set();

  for (const { key, title, test } of reportedCases(report, { root, config })) {
    if (!expected.has(key)) {
      assert.ok(!exact, `Unexpected contract case: ${key}`);
      continue;
    }
    const id = [...expected.get(key)].join(', ');
    assert.ok(!found.has(key), `Duplicate contract case ${id}: ${title}`);
    found.add(key);
    assert.equal(test.expectedStatus, 'passed', `Disabled contract case ${id}: ${title}`);
    if (run) verifyAttempt(test, `${id}: ${title}`);
  }
  for (const [key, ids] of expected) {
    assert.ok(found.has(key), `Missing contract case ${[...ids].join(', ')}: ${key}`);
  }
  return found.size;
}
