import assert from 'node:assert/strict';
import { relative, resolve } from 'node:path';
import { browserCoordinates } from './inventory.mjs';

function failedStep(steps = []) {
  for (const step of steps) {
    const child = failedStep(step.steps);
    if (child) return `${step.title} > ${child}`;
    if (step.error) return step.title;
  }
  return undefined;
}

export function verifyAttempt(test, description) {
  assert.equal(test.results.length, 1, `Expected a single attempt for ${description}`);
  const [attempt] = test.results;
  if (attempt.status === 'passed') return;

  const step = failedStep(attempt.steps);
  const { file, line, column } = attempt.errorLocation ?? attempt.error?.location ?? {};
  const details = [
    step && `Failed step: ${step}`,
    file && line && `Location: ${file}:${line}${column ? `:${column}` : ''}`,
    (attempt.error?.message ?? attempt.errors?.[0]?.message)?.split('\n')[0],
  ].filter(Boolean);
  assert.equal(attempt.status, 'passed', [`Contract failed ${description}`, ...details].join('\n'));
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

  function collect(suite, file, groups) {
    for (const spec of suite.specs ?? []) {
      const title = [...groups, spec.title].join(' ');
      for (const test of spec.tests) {
        const key = JSON.stringify([config, test.projectName, file, title]);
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
    }
    for (const group of suite.suites ?? []) collect(group, file, [...groups, group.title]);
  }

  for (const suite of report.suites) {
    // Playwright attributes helper-generated specs to their declaration line.
    // The containing file suite carries the actual test file selected by the runner.
    const file = relative(root, resolve(report.config.rootDir, suite.file)).replaceAll('\\', '/');
    collect(suite, file, []);
  }
  for (const [key, ids] of expected) {
    assert.ok(found.has(key), `Missing contract case ${[...ids].join(', ')}: ${key}`);
  }
  return found.size;
}
