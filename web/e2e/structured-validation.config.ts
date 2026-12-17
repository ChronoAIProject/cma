import { defineConfig } from '@playwright/test';
import { mkdtempSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';

const baseURL = process.env.CMA_VALIDATION_PREVIEW_URL ?? 'http://127.0.0.1:4587';
if (!['127.0.0.1', 'localhost'].includes(new URL(baseURL).hostname))
  throw new Error('Form validation checks require a loopback fixture server.');
export default defineConfig({
  testDir: '.',
  testMatch: 'structured-validation.check.ts',
  workers: 1,
  retries: 0,
  forbidOnly: true,
  outputDir: mkdtempSync(join(tmpdir(), 'cma-structured-validation-')),
  webServer: {
    command: `npm run dev:fixtures -- --host 127.0.0.1 --port ${Number(new URL(baseURL).port) || 80} --strictPort`,
    url: baseURL,
    reuseExistingServer: false,
  },
  use: { baseURL, launchOptions: { executablePath: process.env.CMA_E2E_BROWSER_PATH } },
});
