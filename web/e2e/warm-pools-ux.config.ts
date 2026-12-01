import { mkdtempSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { defineConfig } from '@playwright/test';

const baseURL = 'http://127.0.0.1:4698';
export default defineConfig({
  testDir: '.',
  testMatch: ['warm-pools-ux.check.ts'],
  workers: 1,
  retries: 0,
  forbidOnly: true,
  timeout: 30_000,
  reporter: 'list',
  outputDir: mkdtempSync(join(tmpdir(), 'cma-warm-pools-ux-')),
  use: {
    baseURL,
    serviceWorkers: 'block',
    trace: 'off',
    screenshot: 'only-on-failure',
    launchOptions: { executablePath: process.env.CMA_E2E_BROWSER_PATH },
  },
  webServer: {
    command: 'npm run preview -- --host 127.0.0.1 --port 4698 --strictPort',
    url: baseURL,
    reuseExistingServer: false,
  },
});
