import { mkdtempSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { defineConfig } from '@playwright/test';

const baseURL = 'http://127.0.0.1:4726';

export default defineConfig({
  testDir: '.',
  testMatch: 'catalog-search-feedback.check.ts',
  workers: 2,
  retries: 0,
  forbidOnly: true,
  reporter: 'list',
  outputDir:
    process.env.CMA_CATALOG_SEARCH_FEEDBACK_EVIDENCE_DIR ??
    mkdtempSync(join(tmpdir(), 'cma-catalog-search-feedback-')),
  use: {
    baseURL,
    serviceWorkers: 'block',
    screenshot: 'only-on-failure',
    launchOptions: { executablePath: process.env.CMA_E2E_BROWSER_PATH },
  },
  webServer: {
    command: 'npm run preview -- --host 127.0.0.1 --port 4726 --strictPort',
    url: baseURL,
    reuseExistingServer: false,
  },
});
