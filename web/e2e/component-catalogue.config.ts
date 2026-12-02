import { defineConfig } from '@playwright/test';

const baseURL = 'http://127.0.0.1:4743';

export default defineConfig({
  testDir: '.',
  testMatch: 'component-catalogue.check.ts',
  workers: 1,
  forbidOnly: true,
  outputDir: process.env.CMA_CATALOGUE_TEST_OUTPUT ?? 'test-results/component-catalogue',
  use: { baseURL, browserName: 'chromium', serviceWorkers: 'block' },
  webServer: {
    command: 'npm run dev:fixtures -- --host 127.0.0.1 --port 4743 --strictPort',
    url: baseURL,
    reuseExistingServer: false,
  },
});
