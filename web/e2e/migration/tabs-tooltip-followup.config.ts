import { defineConfig } from '@playwright/test';

export default defineConfig({
  testDir: '.',
  testMatch: 'tabs-tooltip-followup.check.ts',
  workers: 1,
  forbidOnly: true,
  use: {
    baseURL: 'http://127.0.0.1:5515',
    launchOptions: { executablePath: process.env.CMA_E2E_BROWSER_PATH },
  },
});
