import { defineConfig } from '@playwright/test';

const baseURL = process.env.CMA_ROUTER_PREVIEW_URL ?? 'http://127.0.0.1:4537';
if (!['127.0.0.1', 'localhost'].includes(new URL(baseURL).hostname))
  throw new Error('Router checks require a loopback preview.');

/** The history of each browser differs: its limits, its entries after a reload, and its events. */
export default defineConfig({
  testDir: '.',
  testMatch: ['router.check.ts', 'documents-legacy-history.check.ts'],
  workers: 1,
  retries: 0,
  forbidOnly: true,
  timeout: 45_000,
  reporter: 'list',
  outputDir: '../test-results/router',
  projects: (['chromium', 'firefox', 'webkit'] as const).map((browserName) => ({
    name: browserName,
    use: { browserName },
  })),
  webServer: {
    command: `npm run preview -- --host 127.0.0.1 --port ${Number(new URL(baseURL).port) || 80} --strictPort`,
    url: baseURL,
    reuseExistingServer: false,
    timeout: 30_000,
  },
  use: { baseURL, serviceWorkers: 'block', trace: 'off', screenshot: 'off', video: 'off' },
});
