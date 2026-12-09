import { defineConfig } from '@playwright/test';

const baseURL = 'http://127.0.0.1:5518';
export default defineConfig({
  testDir: '.',
  testMatch: 'form-foundation.check.ts',
  workers: 1,
  retries: 0,
  forbidOnly: true,
  outputDir: '../test-results/form-foundation',
  webServer: {
    command: 'npm run dev:fixtures -- --host 127.0.0.1 --port 5518 --strictPort',
    url: baseURL,
    reuseExistingServer: false,
  },
  use: {
    baseURL,
    launchOptions: { executablePath: process.env.CMA_E2E_BROWSER_PATH },
  },
});
