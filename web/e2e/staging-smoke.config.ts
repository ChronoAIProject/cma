import { mkdtempSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join, resolve } from 'node:path';
import { defineConfig } from '@playwright/test';
import { origin, required } from './environment';

// Run explicitly with CMA_STAGING_SMOKE_URL and CMA_STAGING_SMOKE_STORAGE_STATE.
// CMA_STAGING_SMOKE_OUTPUT_PARENT optionally selects an existing directory for private evidence.
const target = required(process.env.CMA_STAGING_SMOKE_URL, 'CMA_STAGING_SMOKE_URL');
const loopback = /^http:\/\/(?:127\.0\.0\.1|localhost)(?::\d+)?\/?$/.test(target);
const baseURL = loopback ? new URL(target).origin : origin(target, 'CMA_STAGING_SMOKE_URL');
const storageState = resolve(
  required(process.env.CMA_STAGING_SMOKE_STORAGE_STATE, 'CMA_STAGING_SMOKE_STORAGE_STATE'),
);
const evidence = mkdtempSync(
  join(resolve(process.env.CMA_STAGING_SMOKE_OUTPUT_PARENT ?? tmpdir()), 'cma-staging-smoke-'),
);

process.env.PLAYWRIGHT_NO_COPY_PROMPT = '1';
export default defineConfig({
  testDir: '.',
  // This opt-in filename is outside the default *.pw.ts and CI *.check.ts selections.
  testMatch: 'staging-smoke.journey.ts',
  workers: 1,
  retries: 0,
  forbidOnly: true,
  reporter: 'dot',
  outputDir: join(evidence, 'runner'),
  preserveOutput: 'never',
  timeout: 240_000,
  expect: { timeout: 10_000 },
  use: {
    baseURL,
    storageState,
    viewport: { width: 1440, height: 1000 },
    navigationTimeout: 15_000,
    serviceWorkers: 'block',
    trace: 'off',
    screenshot: 'off',
    video: 'off',
    launchOptions: { executablePath: process.env.CMA_E2E_BROWSER_PATH },
  },
});
