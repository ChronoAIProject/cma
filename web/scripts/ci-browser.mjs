import assert from 'node:assert/strict';
import { spawn } from 'node:child_process';
import { mkdir, readFile } from 'node:fs/promises';
import { join } from 'node:path';
import { setTimeout as delay } from 'node:timers/promises';
import { runBounded } from '../../.github/scripts/install-contract-browser.mjs';
import { verifyBrowserReport } from './ui-contracts/browser-report.mjs';
import { browserShardCases, focusArgs } from './ci-browser-inventory.mjs';

const browserConfig = 'node_modules/playwright/cli.js';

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
  const names = (process.env.WEB_SPECS || '').split(',').filter(Boolean);
  const focus = process.env.WEB_FOCUS || '';
  assert.ok(Object.hasOwn(focusArgs, focus), 'Unknown browser focus');
  const identifier = /^[a-z0-9][a-z0-9-]*$/;
  assert.ok([shard, config, ...names].every((name) => name && identifier.test(name)));
  assert.ok(!project || identifier.test(project));
  assert.ok(['', 'preview'].includes(serverType));
  assert.ok(serverType ? Number.isInteger(port) && port >= 1024 && port <= 65535 : port === 0);
  assert.ok(Number.isInteger(minutes) && minutes >= 1 && minutes <= 30);
  const { config: requiredConfig, required } = browserShardCases(shard);
  assert.equal(`e2e/${config}.config.ts`, requiredConfig, 'Wrong config for the required shard');
  const verification = {
    root: process.cwd(),
    config: requiredConfig,
    expected: required,
    exact: true,
  };
  assert.equal(process.env.CMA_REQUEST_BASELINE, undefined, 'Use the required polling budget');
  const folder = join(process.env.RUNNER_TEMP, 'web-browser-' + shard);
  await mkdir(folder, { recursive: true });
  assert.match(process.env.GITHUB_SHA, /^[0-9a-f]{40}$/, 'Missing candidate revision');
  const downloaded = JSON.parse(await readFile('dist/build-info.json', 'utf8'));
  assert.equal(
    downloaded.revision,
    process.env.GITHUB_SHA,
    'Downloaded preview must match this checkout',
  );

  const origin = 'http://127.0.0.1:' + port;
  const settings = {
    ...process.env,
    CMA_PREVIEW_URL: origin,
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
      const response = await requireResponse(origin + '/build-info.json', /json/, deadline, server);
      const identity = await response.json();
      assert.equal(
        identity.revision,
        process.env.GITHUB_SHA,
        'Preview revision must match this checkout',
      );
    }
    async function report(name, extra, timeoutMs) {
      const path = join(folder, name + '.json');
      await runBounded(process.execPath, [browserConfig, 'test', ...extra, ...args], {
        timeoutMs,
        env: { ...settings, PLAYWRIGHT_JSON_OUTPUT_FILE: path },
      });
      return JSON.parse(await readFile(path, 'utf8'));
    }

    verifyBrowserReport(await report('discovery', ['--list'], 30_000), verification);
    const run = await report(
      'run',
      ['--global-timeout=' + minutes * 60_000],
      minutes * 60_000 + 10_000,
    );
    const count = verifyBrowserReport(run, { ...verification, run: true });
    console.log(shard + ': ' + count + ' browser cases passed');
    if (config === 'agent-open') {
      const cold = run.suites
        .flatMap((suite) => suite.specs ?? [])
        .find((spec) => spec.title === 'LOCAL Agent opening cold');
      const timing = cold?.tests[0]?.results[0]?.attachments.find(
        (attachment) => attachment.name === 'opening-median',
      );
      assert.ok(timing?.path, 'Missing successful cold opening timing receipt');
      const receipt = JSON.parse(await readFile(timing.path, 'utf8'));
      const { samples, median } = receipt;
      assert.ok(
        Array.isArray(samples) &&
          samples.length === 3 &&
          samples.every(Number.isFinite) &&
          Number.isFinite(median),
        'Invalid successful cold opening timing receipt',
      );
      console.log(
        `${shard}: cold rendered readiness median ${median.toFixed(2)} ms ` +
          `(${samples.map((elapsed) => elapsed.toFixed(2)).join(', ')} ms)`,
      );
    }
  } finally {
    stop();
    process.removeListener('exit', stop);
  }
}

await main().catch((error) => {
  console.error(error.message);
  process.exitCode = 1;
});
