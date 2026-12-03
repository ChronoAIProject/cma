import { defineConfig } from '@playwright/test';

export default defineConfig({
  testDir: '.',
  testMatch: 's2b-10d.check.ts',
  workers: 1,
  forbidOnly: true,
  use: {
    baseURL: process.env.CMA_E2E_BASE_URL ?? 'http://127.0.0.1:4173',
    contextOptions: { reducedMotion: 'reduce' },
    launchOptions: { executablePath: process.env.CMA_E2E_BROWSER_PATH },
  },
});
