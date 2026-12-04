import { mkdtempSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { defineConfig } from '@playwright/test';

const baseURL = 'http://127.0.0.1:4698';
export default defineConfig({
  testDir: '.',
  testMatch: 'github-connection-w1.check.ts',
  workers: 2,
  retries: 0,
  forbidOnly: true,
  reporter: 'list',
  outputDir:
    process.env.CMA_GITHUB_CONNECTION_EVIDENCE ?? mkdtempSync(join(tmpdir(), 'cma-github-')),
  webServer: {
    command: 'npm run preview -- --host 127.0.0.1 --port 4698 --strictPort',
    url: baseURL,
    reuseExistingServer: false,
  },
  use: {
    baseURL,
    serviceWorkers: 'block',
    screenshot: 'only-on-failure',
  },
});
