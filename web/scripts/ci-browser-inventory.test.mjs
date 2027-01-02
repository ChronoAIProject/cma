import assert from 'node:assert/strict';
import { execFileSync } from 'node:child_process';
import { resolve } from 'node:path';
import { test } from 'node:test';
import { fileURLToPath } from 'node:url';
import { browserShardCases, browserShards } from './ci-browser-inventory.mjs';
import suites from './ci-browser-inventory.json' with { type: 'json' };
import { verifyAttempt, verifyBrowserReport } from './ui-contracts/browser-report.mjs';

const root = fileURLToPath(new URL('../', import.meta.url));

test('the required shards partition every registered browser coordinate once', () => {
  const mandatory = suites.flatMap(({ config, spec, titles, projects }) =>
    projects.flatMap((project) =>
      titles.map((title) => JSON.stringify([config, project, spec, title])),
    ),
  );
  const assigned = Object.keys(browserShards).flatMap((shard) => [
    ...browserShardCases(shard).required.keys(),
  ]);
  assert.equal(
    new Set(assigned).size,
    assigned.length,
    'A browser case belongs to multiple shards',
  );
  assert.deepEqual(assigned.sort(), mandatory.sort());
  assert.equal(assigned.length, 323);
});

test('opening shards match Playwright discovery in all three engines', () => {
  const config = 'e2e/agent-open.config.ts';
  const expected = new Map(
    ['chromium', 'firefox', 'webkit'].flatMap((engine) => [
      ...browserShardCases('opening-' + engine).required,
    ]),
  );
  const discovery = execFileSync(
    process.execPath,
    ['node_modules/playwright/cli.js', 'test', '--config', config, '--list', '--reporter=json'],
    {
      cwd: root,
      encoding: 'utf8',
      env: { ...process.env, CMA_OPEN_FIRST_TEXT_SEND: '1' },
      timeout: 30_000,
    },
  );
  verifyBrowserReport(JSON.parse(discovery), { root, config, expected, exact: true });
});

function passedReport(config, required) {
  const files = new Map();
  const projects = new Set();
  for (const key of required.keys()) {
    const [, project, spec, title] = JSON.parse(key);
    projects.add(project);
    const file = spec.replace(/^e2e\//, '');
    if (!files.has(file)) files.set(file, { file, specs: [] });
    files.get(file).specs.push({
      title,
      tests: [{ projectName: project, expectedStatus: 'passed', results: [{ status: 'passed' }] }],
    });
  }
  return {
    config: {
      configFile: resolve(root, config),
      rootDir: resolve(root, 'e2e'),
      workers: 1,
      forbidOnly: true,
      projects: [...projects].map((name) => ({ name, retries: 0, repeatEach: 1 })),
    },
    errors: [],
    suites: [...files.values()],
  };
}

test('shard evidence rejects narrowed, extra, duplicate and incomplete results', () => {
  const { config, required } = browserShardCases('html-chromium');
  const verify = (report) =>
    verifyBrowserReport(report, { root, config, expected: required, exact: true, run: true });
  const complete = passedReport(config, required);
  assert.equal(verify(complete), 71);
  for (const [edit, failure] of [
    [(report) => report.suites.pop(), /Missing contract case/],
    [(report) => report.suites[0].specs.pop(), /Missing contract case/],
    [
      (report) => {
        const item = report.suites[0].specs[0];
        item.tests[0].projectName = 'webkit';
      },
      /Unexpected contract case/,
    ],
    [(report) => (report.suites[0].specs[0].title += ' extra'), /Unexpected contract case/],
    [(report) => report.suites[0].specs.push(report.suites[0].specs[0]), /Duplicate contract case/],
    [(report) => (report.config.workers = 2), /Unexpected browser worker count/],
  ]) {
    const report = structuredClone(complete);
    edit(report);
    assert.throws(() => verify(report), failure);
  }
  for (const status of ['failed', 'skipped', 'timedOut', 'interrupted', undefined]) {
    const report = structuredClone(complete);
    report.suites[0].specs[0].tests[0].results = status ? [{ status }] : [];
    assert.throws(() => verify(report), /Contract failed|Expected a single attempt/);
  }
});

test('browser failure reports the failing step and location', () => {
  const error = { message: 'The retiring row was still visible' };
  const attempt = {
    status: 'failed',
    error,
    errorLocation: { file: 'e2e/resource-query-identity.check.ts', line: 52, column: 5 },
    steps: [
      { title: 'Initial read' },
      { title: 'Revalidate access', steps: [{ title: 'Withdraw old rows', error }] },
    ],
  };
  assert.throws(
    () => verifyAttempt({ results: [attempt] }, 'resource inventory'),
    /Contract failed resource inventory\nFailed step: Revalidate access > Withdraw old rows\nLocation: e2e\/resource-query-identity\.check\.ts:52:5\nThe retiring row was still visible/,
  );
  assert.throws(
    () => verifyAttempt({ results: [{ ...attempt, steps: undefined }] }, 'resource inventory'),
    /Contract failed resource inventory\nLocation: e2e\/resource-query-identity\.check\.ts:52:5\nThe retiring row was still visible/,
  );
});
