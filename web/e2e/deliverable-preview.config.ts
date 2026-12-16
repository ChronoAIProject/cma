import { defineConfig } from '@playwright/test';
import { mkdtempSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';

export default defineConfig({
  testDir: '.',
  testMatch: ['deliverable-preview.check.ts', 'markdown-deliverable-preview.check.ts'],
  workers: 1,
  retries: 0,
  forbidOnly: true,
  timeout: 45_000,
  reporter: 'list',
  outputDir: mkdtempSync(join(tmpdir(), 'cma-deliverable-preview-')),
  use: {
    baseURL: process.env.CMA_PREVIEW_URL,
    serviceWorkers: 'block',
    trace: 'retain-on-failure',
    screenshot: 'only-on-failure',
    video: 'off',
    launchOptions: { executablePath: process.env.CMA_E2E_BROWSER_PATH },
  },
});
