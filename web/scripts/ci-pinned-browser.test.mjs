import assert from 'node:assert/strict';
import { spawnSync } from 'node:child_process';
import { mkdirSync, mkdtempSync, readFileSync, readdirSync, rmSync, writeFileSync } from 'node:fs';
import { createRequire } from 'node:module';
import { tmpdir } from 'node:os';
import { dirname, join } from 'node:path';
import { test } from 'node:test';

const require = createRequire(import.meta.url);
const yaml = require('js-yaml');
const cli = join(dirname(require.resolve('playwright/package.json')), 'cli.js');
const browsersFile = join(
  dirname(require.resolve('playwright-core/package.json')),
  'browsers.json',
);
const { browsers } = JSON.parse(readFileSync(browsersFile, 'utf8'));
const chromium = browsers.find(({ name }) => name === 'chromium');
assert.ok(chromium?.revision && chromium.browserVersion, 'Missing locked Chromium metadata');

for (const [workflow, jobNames] of [
  ['ci-web-journeys.yml', ['web-journeys']],
  ['ci-web.yml', ['web-lifecycle', 'web-design', 'web-conversation']],
]) {
  const { jobs } = yaml.load(
    readFileSync(new URL(`../../.github/workflows/${workflow}`, import.meta.url), 'utf8'),
  );
  for (const name of jobNames) {
    test(`${name} can resolve locked Chromium with an empty cache`, (t) => {
      const cache = mkdtempSync(join(tmpdir(), 'cma-chromium-download-'));
      t.after(() => rmSync(cache, { recursive: true, force: true }));
      const runner = jobs[name]['runs-on'];
      // Simulate the Ubuntu 26.04 image that exposed the moving-label regression.
      const release =
        runner === 'ubuntu-latest' ? '26.04' : /^ubuntu-(\d+\.\d+)$/.exec(runner)?.[1];
      assert.ok(release, `Expected an Ubuntu runner for ${name}`);
      const platform = `ubuntu${release}-x64`;
      const result = spawnSync(
        process.execPath,
        [cli, 'install', '--dry-run', '--no-shell', 'chromium'],
        {
          encoding: 'utf8',
          timeout: 10_000,
          env: {
            ...process.env,
            PLAYWRIGHT_BROWSERS_PATH: cache,
            PLAYWRIGHT_HOST_PLATFORM_OVERRIDE: platform,
            PLAYWRIGHT_DOWNLOAD_HOST: 'http://127.0.0.1:9',
            PLAYWRIGHT_CHROMIUM_DOWNLOAD_HOST: 'http://127.0.0.1:9',
          },
        },
      );
      assert.ifError(result.error);
      assert.equal(result.status, 0, `Playwright download plan failed on ${platform}`);
      const [chromiumPlan] = result.stdout.split('\n\n');
      assert.ok(
        chromiumPlan.includes(`chromium v${chromium.revision})`),
        'Expected locked revision',
      );
      // The dry run exits successfully even when the download table has no URL.
      assert.ok(
        chromiumPlan.includes('Download url:') &&
          chromiumPlan.includes(`/${chromium.browserVersion}/linux64/chrome-linux64.zip`),
        `Locked Chromium has no Linux x64 download on ${platform} (${runner})`,
      );
      assert.deepEqual(readdirSync(cache), []);
    });
  }
}

test('the screenshot Chrome gate accepts a channel field and requires the exact pin', (t) => {
  const { jobs } = yaml.load(
    readFileSync(
      new URL('../../.github/workflows/ci-web-screenshots.yml', import.meta.url),
      'utf8',
    ),
  );
  const { run } = jobs['screenshot-regression'].steps.find(
    ({ name }) => name === 'Install and identify pinned Linux x64 Chrome',
  );
  const lines = run.split('\n');
  const pin = lines.find((line) => line.startsWith('version='));
  const start = lines.findIndex((line) => line.startsWith('browser='));
  const end = lines.findIndex((line) => line.startsWith("printf 'CMA_E2E_BROWSER_PATH="));
  const checksum = lines.indexOf(
    `printf '%s  %s\\n' 59e3b43f8b3aaa292238fbdcfb36a93127debd53e212510dcdc2cc8812b4b57e "$archive" | sha256sum --check`,
  );
  assert.equal(pin, 'version=158.0.8127.88');
  assert.ok(
    checksum >= 0 && checksum < start && start < end,
    'Verify the archive before the banner',
  );
  const verify = [pin, ...lines.slice(start, end)].join('\n');

  // Exercise the workflow's actual Bash check with only the browser executable replaced.
  const scratch = mkdtempSync(join(tmpdir(), 'cma-screenshot-chrome-'));
  t.after(() => rmSync(scratch, { recursive: true, force: true }));
  const browserDir = join(scratch, 'chrome-linux64');
  mkdirSync(browserDir);
  writeFileSync(
    join(browserDir, 'chrome'),
    '#!/bin/sh\ntest "$1" = --version || exit 2\nprintf "%s\\n" "$CHROME_TEST_BANNER"\n',
    { mode: 0o700 },
  );
  for (const [banner, accepted] of [
    ['Google Chrome for Testing 158.0.8127.88 ', true],
    ['Google Chrome for Testing 158.0.8127.88 beta', true],
    ['Google Chrome for Testing 158.0.8127.88 unknown', true],
    ['Google Chrome for Testing 158.0.8127.88', true],
    ['Google Chrome for Testing 158.0.8127.880 beta', false],
    ['Google Chrome for Testing 158.0.8127.88.1', false],
    ['Google Chrome 158.0.8127.88 beta', false],
    ['Google Chrome for Testing 158.0.8127.88 unexpected', false],
    ['Google Chrome for Testing 158.0.8127.88 beta unexpected', false],
  ]) {
    const result = spawnSync('bash', ['-e', '-c', verify], {
      encoding: 'utf8',
      env: { RUNNER_TEMP: scratch, CHROME_TEST_BANNER: banner },
    });
    assert.ifError(result.error);
    assert.equal(result.signal, null);
    assert.equal(result.status, accepted ? 0 : 1, JSON.stringify(banner));
  }
});
