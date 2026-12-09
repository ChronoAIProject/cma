import { defineConfig } from '@playwright/test';

export default defineConfig({
  testDir: '.',
  testMatch: 's2b-10a.check.ts',
  workers: 1,
  forbidOnly: true,
  use: {
    baseURL: 'http://127.0.0.1:5511',
    contextOptions: { reducedMotion: 'reduce' },
    launchOptions: { executablePath: process.env.CMA_E2E_BROWSER_PATH },
  },
});
