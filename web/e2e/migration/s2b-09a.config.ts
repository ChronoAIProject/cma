import { defineConfig } from '@playwright/test';

const baseURL = 'http://127.0.0.1:4749';

export default defineConfig({
  testMatch: 's2b-09a.check.ts',
  workers: 1,
  forbidOnly: true,
  outputDir: '../test-results/s2b-09a',
  use: { baseURL, browserName: 'chromium', serviceWorkers: 'block' },
  webServer: {
    command: 'npm run dev:fixtures -- --host 127.0.0.1 --port 4749 --strictPort',
    cwd: new URL('../../', import.meta.url).pathname,
    url: baseURL,
    reuseExistingServer: false,
  },
});
