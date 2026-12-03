import assert from 'node:assert/strict';
import { spawnSync } from 'node:child_process';
import { fileURLToPath } from 'node:url';
import { browserConfigs, browserSpecs } from './inventory.mjs';
import { verifyBrowserReport } from './browser-report.mjs';

const root = fileURLToPath(new URL('../../', import.meta.url));

export function browserReport(config, run) {
  assert.ok(browserConfigs().includes(config), `Unregistered config ${config}`);
  const result = spawnSync(
    process.execPath,
    [
      'node_modules/playwright/cli.js',
      'test',
      '--config',
      config,
      '--reporter=json',
      ...(run ? [] : ['--list']),
      ...browserSpecs(config).map((spec) => spec.replaceAll('.', '\\.').concat('$')),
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
