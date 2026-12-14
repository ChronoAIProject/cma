import { defineConfig } from '@playwright/test';

const baseURL = 'http://127.0.0.1:4698';

export default defineConfig({
  testDir: '.',
  testMatch: 'migration/s3f-06.check.ts',
  workers: 1,
  forbidOnly: true,
  use: {
    baseURL,
    browserName: 'chromium',
    serviceWorkers: 'block',
    launchOptions: { executablePath: process.env.CMA_E2E_BROWSER_PATH },
  },
  webServer: {
    command: 'npm run dev:fixtures -- --host 127.0.0.1 --port 4698 --strictPort',
    url: baseURL + '/e2e/event-worker-form.fixture.html',
    reuseExistingServer: false,
  },
});
