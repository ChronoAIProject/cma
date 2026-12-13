import assert from 'node:assert/strict';
import { spawnSync } from 'node:child_process';
import { mkdtempSync, readFileSync, readdirSync, rmSync } from 'node:fs';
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
