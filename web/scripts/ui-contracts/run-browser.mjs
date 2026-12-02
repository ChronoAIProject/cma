import assert from 'node:assert/strict';
import { spawnSync } from 'node:child_process';
import { readFileSync } from 'node:fs';
import { fileURLToPath } from 'node:url';
import { browserConfigs } from './inventory.mjs';
import { verifyBrowserReport } from './browser-report.mjs';

const root = fileURLToPath(new URL('../../', import.meta.url));

export function browserReport(config, run) {
  assert.ok(browserConfigs().includes(config), `Unregistered config ${config}`);
  const source = readFileSync(new URL(config, new URL('../../', import.meta.url)), 'utf8');
  assert.match(source, /\bforbidOnly:\s*true\b/, 'The browser config must forbid focused tests');
  const result = spawnSync(
    process.execPath,
    [
      'node_modules/playwright/cli.js',
      'test',
      '--config',
      config,
      '--reporter=json',
      ...(run ? [] : ['--list']),
    ],
    {
      cwd: root,
      encoding: 'utf8',
      maxBuffer: 32 * 1024 * 1024,
      env: { ...process.env, PLAYWRIGHT_JSON_OUTPUT_FILE: '', PLAYWRIGHT_JSON_OUTPUT_NAME: '' },
    },
  );
  if (result.error) throw result.error;
  assert.ok(result.stdout, result.stderr || `Playwright returned no report for ${config}`);
  return { report: JSON.parse(result.stdout), status: result.status };
}

function runConfig(config, run) {
  const { report, status } = browserReport(config, run);
  const count = verifyBrowserReport(report, { root, config, run });
  assert.equal(status, 0, `Playwright failed for ${config}`);
  console.log(`${config}: ${count} registered browser cases ${run ? 'passed' : 'discovered'}`);
}

if (process.argv[1] === fileURLToPath(import.meta.url)) {
  const [mode, ...configs] = process.argv.slice(2);
  assert.ok(mode === 'discover' || mode === 'run', 'Use discover or run');
  for (const config of configs.length ? configs : browserConfigs())
    runConfig(config, mode === 'run');
}
