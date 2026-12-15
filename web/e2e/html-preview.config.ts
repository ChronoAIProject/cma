import { defineConfig } from '@playwright/test';

const baseURL = 'http://127.0.0.1:4718';

export default defineConfig({
  testDir: '.',
  testMatch: [
    'html-preview.check.ts',
    'html-preview-deliverable.check.ts',
    'html-preview-files-retry.check.ts',
  ],
  workers: 1,
  use: { baseURL, headless: true, serviceWorkers: 'block' },
  projects: [
    {
      name: 'chromium',
      use: {
        browserName: 'chromium',
        launchOptions: { executablePath: process.env.CMA_E2E_BROWSER_PATH },
      },
    },
    { name: 'webkit', use: { browserName: 'webkit' } },
  ],
  webServer: {
    command: 'npm run preview -- --host 127.0.0.1 --port 4718 --strictPort',
    url: baseURL,
    reuseExistingServer: false,
  },
});
