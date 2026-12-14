import assert from 'node:assert/strict';
import { appendFileSync, existsSync, readFileSync } from 'node:fs';
import { createRequire } from 'node:module';
import { dirname, join } from 'node:path';
import { chromium, firefox, webkit } from 'playwright';
import { runBounded } from '../../.github/scripts/install-contract-browser.mjs';

const [name, mode] = process.argv.slice(2);
const engines = { chromium, firefox, webkit };
assert.ok(Object.hasOwn(engines, name), 'Unknown browser engine');
assert.ok(mode === undefined || mode === '--install', 'Unknown browser setup option');

const require = createRequire(import.meta.url);
const core = dirname(require.resolve('playwright-core/package.json'));
const { browsers } = JSON.parse(readFileSync(join(core, 'browsers.json'), 'utf8'));
const pin = browsers.find((entry) => entry.name === name);
assert.ok(pin?.revision && pin.browserVersion, 'Missing locked browser metadata');

const engine = engines[name];
const executablePath = engine.executablePath();
if (mode === '--install' && !existsSync(executablePath)) {
  const cli = join(dirname(require.resolve('playwright/package.json')), 'cli.js');
  await runBounded(
    process.execPath,
    [cli, 'install', ...(name === 'chromium' ? ['--no-shell'] : []), name],
    { timeoutMs: 120_000 },
  );
}
assert.ok(existsSync(executablePath), `Locked ${name} executable is missing`);
const browser = await engine.launch({ executablePath, headless: true, timeout: 20_000 });
try {
  assert.equal(browser.version(), pin.browserVersion, `Unexpected version for locked ${name}`);
  console.log(`${name} ${pin.browserVersion} (Playwright revision ${pin.revision})`);
} finally {
  await browser.close();
}
if (name === 'chromium') {
  appendFileSync(
    process.env.GITHUB_ENV,
    `CMA_E2E_BROWSER_PATH=${executablePath}\nCHROME_PATH=${executablePath}\n`,
  );
}
