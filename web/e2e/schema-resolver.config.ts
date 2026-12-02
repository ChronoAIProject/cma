import { defineConfig } from '@playwright/test';
import { mkdtempSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';

const port = 4587;
const baseURL = `http://127.0.0.1:${String(port)}`;
export default defineConfig({
  testDir: '.',
  testMatch: 'schema-resolver.check.ts',
  workers: 1,
  retries: 0,
  forbidOnly: true,
  outputDir: mkdtempSync(join(tmpdir(), 'schema-resolver-spike-')),
  webServer: {
    command: `npm run dev:fixtures -- --host 127.0.0.1 --port ${String(port)} --strictPort`,
    url: baseURL,
    reuseExistingServer: false,
  },
  use: {
    baseURL,
    launchOptions: { executablePath: process.env.CMA_E2E_BROWSER_PATH },
  },
});
