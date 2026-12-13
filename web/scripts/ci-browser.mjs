import assert from 'node:assert/strict';
import { spawn } from 'node:child_process';
import { mkdir, readFile } from 'node:fs/promises';
import { join } from 'node:path';
import { setTimeout as delay } from 'node:timers/promises';
import { runBounded } from '../../.github/scripts/install-contract-browser.mjs';
import { verifyAttempt } from './ui-contracts/browser-report.mjs';

const browserConfig = 'node_modules/playwright/cli.js';

const readiness = 'twelve-Agent idle tree after management=false|readiness, idle and visibility';
const composer = 'twelve-Agent idle tree after management=true|slow composer refresh';
const focusArgs = {
  '': [],
  readiness: ['--grep', readiness],
  composer: ['--grep', composer],
  other: ['--grep-invert', readiness + '|' + composer],
};

function cases(report, run) {
  const found = new Set();
  function collect(suite, parents) {
    const groups = [...parents, suite.title];
    for (const spec of suite.specs ?? []) {
      for (const test of spec.tests) {
        const name = JSON.stringify([suite.file, groups, spec.title, test.projectName]);
        assert.ok(!found.has(name), 'Duplicate browser case: ' + name);
        assert.equal(test.expectedStatus, 'passed', 'Disabled browser case: ' + name);
        if (run) verifyAttempt(test, name);
        found.add(name);
      }
    }
    for (const child of suite.suites ?? []) collect(child, groups);
  }
  assert.deepEqual(report.errors, [], 'Playwright reported errors');
  assert.ok(report.config.workers > 0 && report.config.workers <= 2, 'Invalid worker count');
  for (const suite of report.suites) collect(suite, []);
  assert.ok(found.size, 'No browser cases discovered');
  return found;
}

async function requireResponse(url, type, deadline, server) {
  while (Date.now() < deadline && server.exitCode === null && server.signalCode === null) {
    let response;
    try {
      response = await fetch(url, {
        redirect: 'error',
        signal: AbortSignal.timeout(1000),
      });
    } catch (error) {
      if (error.name !== 'TimeoutError' && error.cause?.code !== 'ECONNREFUSED') throw error;
    }
    if (response) {
      const contentType = response.headers.get('content-type') ?? '';
      if (response.ok && type.test(contentType)) return response;
      await response.body?.cancel();
      throw new Error('Unexpected preview response for ' + new URL(url).pathname);
    }
    await delay(250);
  }
  throw new Error('Preview did not start at loopback port ' + new URL(url).port);
}

function stopServer(server) {
  if (!server) return;
  try {
    process.kill(-server.pid, 'SIGTERM');
  } catch (error) {
    if (error.code !== 'ESRCH') throw error;
  }
}

async function main() {
  const {
    WEB_SHARD: shard,
    WEB_CONFIG: config,
    WEB_PROJECT: project,
    WEB_SERVER: serverType,
  } = process.env;
  const port = Number(process.env.WEB_PORT);
  const minutes = Number(process.env.WEB_MINUTES);
  const instances = Number(process.env.WEB_INSTANCES);
  const names = (process.env.WEB_SPECS || '').split(',').filter(Boolean);
  const focus = process.env.WEB_FOCUS || '';
  assert.ok(Object.hasOwn(focusArgs, focus), 'Unknown browser focus');
  const identifier = /^[a-z0-9][a-z0-9-]*$/;
  assert.ok([shard, config, ...names].every((name) => name && identifier.test(name)));
  assert.ok(!project || identifier.test(project));
  assert.ok(['', 'preview', 'dev:fixtures'].includes(serverType));
  assert.ok(serverType ? Number.isInteger(port) && port >= 1024 && port <= 65535 : port === 0);
  assert.ok(Number.isInteger(minutes) && minutes >= 1 && minutes <= 30);
  assert.ok(Number.isInteger(instances) && instances >= 0);
  assert.equal(process.env.CMA_REQUEST_BASELINE, undefined, 'Use the required polling budget');
  const folder = join(process.env.RUNNER_TEMP, 'web-browser-' + shard);
  await mkdir(folder, { recursive: true });

  const origin = 'http://127.0.0.1:' + port;
  const settings = {
    ...process.env,
    CMA_PREVIEW_URL: origin,
    CMA_AUTHORING_PREVIEW_URL: origin,
    CMA_PROVENANCE_PREVIEW_URL: origin,
    CMA_OPEN_URL: origin,
    CMA_UI_PERF_URL: origin,
    CMA_OPEN_CHROMIUM: process.env.CMA_E2E_BROWSER_PATH,
  };
  const args = [
    '--config',
    'e2e/' + config + '.config.ts',
    '--reporter=json',
    '--retries=0',
    '--forbid-only',
    '--output',
    join(folder, 'results'),
    ...(project ? ['--project=' + project] : []),
    ...focusArgs[focus],
    '--',
    ...names.map((name) => '(^|/)' + name + '\\.check\\.ts$'),
  ];
  const server = serverType
    ? spawn(
        'npm',
        ['run', serverType, '--', '--host', '127.0.0.1', '--port', String(port), '--strictPort'],
        {
          detached: true,
          stdio: 'ignore',
        },
      )
    : undefined;
  const stop = () => stopServer(server);
  process.once('exit', stop);
  try {
    if (server) {
      const deadline = Date.now() + 30_000;
      if (serverType === 'preview') {
        const response = await requireResponse(
          origin + '/build-info.json',
          /json/,
          deadline,
          server,
        );
        const identity = await response.json();
        assert.equal(
          identity.revision,
          process.env.GITHUB_SHA,
          'Preview revision must match this checkout',
        );
      } else {
        const fixture = origin + '/e2e/migration/profile-authoring.fixture.';
        await (await requireResponse(fixture + 'html', /html/, deadline, server)).body?.cancel();
        await (
          await requireResponse(fixture + 'tsx', /javascript/, deadline, server)
        ).body?.cancel();
      }
    }
    async function report(name, extra, timeoutMs) {
      const path = join(folder, name + '.json');
      await runBounded(process.execPath, [browserConfig, 'test', ...extra, ...args], {
        timeoutMs,
        env: { ...settings, PLAYWRIGHT_JSON_OUTPUT_FILE: path },
      });
      return JSON.parse(await readFile(path, 'utf8'));
    }

    const discovery = cases(await report('discovery', ['--list'], 30_000), false);
    if (instances) assert.equal(discovery.size, instances, 'Unexpected browser case count');
    const run = await report(
      'run',
      ['--global-timeout=' + minutes * 60_000],
      minutes * 60_000 + 10_000,
    );
    assert.deepEqual(cases(run, true), discovery, 'Browser results differ from discovery');
    console.log(shard + ': ' + discovery.size + ' browser cases passed');
  } finally {
    stop();
    process.removeListener('exit', stop);
  }
}

await main().catch((error) => {
  console.error(error.message);
  process.exitCode = 1;
});
