import { defineConfig } from '@playwright/test';

const port = process.env.CMA_CATALOGUE_PORT ?? '4743';
if (!/^\d{1,5}$/.test(port)) throw new Error('The component catalogue needs a loopback port.');
const baseURL = `http://127.0.0.1:${port}`;

export default defineConfig({
  testDir: '.',
  testMatch: [
    'component-catalogue.check.ts',
    'component-catalogue-feedback.check.ts',
    'component-styles.check.ts',
  ],
  workers: 1,
  forbidOnly: true,
  outputDir: process.env.CMA_CATALOGUE_TEST_OUTPUT ?? 'test-results/component-catalogue',
  use: {
    baseURL,
    browserName: 'chromium',
    serviceWorkers: 'block',
    launchOptions: { executablePath: process.env.CMA_E2E_BROWSER_PATH },
  },
  webServer: {
    command: `npm run dev:fixtures -- --host 127.0.0.1 --port ${port} --strictPort`,
    url: baseURL,
    reuseExistingServer: false,
  },
});
