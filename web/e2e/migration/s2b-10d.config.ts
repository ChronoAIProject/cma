import { defineConfig } from '@playwright/test';

export default defineConfig({
  testDir: '.',
  testMatch: 's2b-10d.check.ts',
  workers: 1,
  forbidOnly: true,
  use: {
    contextOptions: { reducedMotion: 'reduce' },
    launchOptions: { executablePath: process.env.CMA_E2E_BROWSER_PATH },
  },
});
