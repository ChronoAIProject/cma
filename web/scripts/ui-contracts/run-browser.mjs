import assert from 'node:assert/strict';
import { spawnSync } from 'node:child_process';
import { fileURLToPath } from 'node:url';
import { browserConfigs, browserCoordinates } from './inventory.mjs';
import { verifyBrowserReport } from './browser-report.mjs';

const root = fileURLToPath(new URL('../../', import.meta.url));

/** The registered cases of one part, such as 2/3. Each spec file belongs to exactly one part. */
export function browserPart(config, part = '1/1') {
  assert.match(part, /^[1-9]\d*\/[1-9]\d*$/, `Unknown part ${part}`);
  const [index, total] = part.split('/').map(Number);
  assert.ok(index <= total, `Unknown part ${part}`);
  const specs = new Map();
  for (const entry of browserCoordinates(config)) {
    const spec = JSON.parse(entry[0])[2];
    specs.set(spec, [...(specs.get(spec) ?? []), entry]);
  }
  assert.ok(total <= specs.size, `Not enough files for ${part} of ${config}`);
  const parts = Array.from({ length: total }, () => []);
  for (const entries of [...specs.values()].sort((a, b) => b.length - a.length))
    parts.reduce((least, next) => (next.length < least.length ? next : least)).push(...entries);
  return new Map(parts[index - 1]);
}

export function browserReport(config, run, expected = browserPart(config)) {
  assert.ok(browserConfigs().includes(config), `Unregistered config ${config}`);
  const specs = new Set([...expected.keys()].map((key) => JSON.parse(key)[2]));
  const result = spawnSync(
    process.execPath,
    [
      'node_modules/playwright/cli.js',
      'test',
      '--config',
      config,
      '--reporter=json',
      // The CI steps stop after five minutes. End before, so that the report is still written.
      run ? '--global-timeout=285000' : '--list',
      ...[...specs].map((spec) => spec.replaceAll('.', '\\.').concat('$')),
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

function runConfig(config, run, part) {
  const expected = browserPart(config, part);
  const { report, status } = browserReport(config, run, expected);
  const count = verifyBrowserReport(report, { root, config, run, expected });
  assert.equal(status, 0, `Playwright failed for ${config}`);
  console.log(`${config}: ${count} registered browser cases ${run ? 'passed' : 'discovered'}`);
}

if (process.argv[1] === fileURLToPath(import.meta.url)) {
  const [mode, ...options] = process.argv.slice(2);
  assert.ok(mode === 'discover' || mode === 'run', 'Use discover or run');
  const configs = options.filter((option) => !option.startsWith('--part='));
  const part = options.find((option) => option.startsWith('--part='))?.slice('--part='.length);
  for (const config of configs.length ? configs : browserConfigs())
    runConfig(config, mode === 'run', part);
}
