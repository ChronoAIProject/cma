import { defineConfig } from '@playwright/test';
import { fileURLToPath } from 'node:url';

const origin = 'http://127.0.0.1:4692';

export default defineConfig({
  testDir: '.',
  testMatch: [
    'authorized-query.check.ts',
    'bot-query-identity.check.ts',
    'agents-inventory-accessibility.check.ts',
    'resource-query-identity.check.ts',
  ],
  workers: 1,
  retries: 0,
  forbidOnly: true,
  reporter: 'list',
  outputDir: '../node_modules/.cache/authorized-query-browser',
  webServer: {
    command: 'npm run dev:fixtures -- --host 127.0.0.1 --port 4692 --strictPort',
    cwd: fileURLToPath(new URL('../', import.meta.url)),
    url: origin,
    reuseExistingServer: false,
  },
  use: {
    baseURL: origin,
    browserName: 'chromium',
    serviceWorkers: 'block',
    launchOptions: { executablePath: process.env.CMA_E2E_BROWSER_PATH },
  },
});
