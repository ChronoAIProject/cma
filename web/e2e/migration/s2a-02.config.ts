import { defineConfig } from '@playwright/test';

const baseURL = 'http://127.0.0.1:5527';

export default defineConfig({
  testDir: '..',
  testMatch: ['**/s2a-02.check.ts', '**/command-search-selection.check.ts'],
  workers: 1,
  forbidOnly: true,
  outputDir: '../test-results/s2a-02',
  projects: [
    { name: 'normal-motion', use: { contextOptions: { reducedMotion: 'no-preference' } } },
    { name: 'reduced-motion', use: { contextOptions: { reducedMotion: 'reduce' } } },
  ],
  use: {
    baseURL,
    browserName: 'chromium',
    serviceWorkers: 'block',
    launchOptions: { executablePath: process.env.CMA_E2E_BROWSER_PATH },
  },
  webServer: {
    command: 'npm run dev:fixtures -- --host 127.0.0.1 --port 5527 --strictPort',
    cwd: new URL('../../', import.meta.url).pathname,
    url: baseURL,
    reuseExistingServer: false,
  },
});
