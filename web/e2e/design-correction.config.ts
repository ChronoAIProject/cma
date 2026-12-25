import { defineConfig } from '@playwright/test';

const baseURL = process.env.CMA_DESIGN_PREVIEW_URL ?? 'http://127.0.0.1:4644';
if (!['127.0.0.1', 'localhost'].includes(new URL(baseURL).hostname))
  throw new Error('Design checks require a loopback preview.');

export default defineConfig({
  testDir: '.',
  testMatch: [
    'design-correction.check.ts',
    'task-home-states.check.ts',
    'theme-palette.check.ts',
    'sign-in-landing-focus.check.ts',
  ],
  workers: 1,
  retries: 0,
  forbidOnly: true,
  timeout: 45_000,
  reporter: 'list',
  outputDir: process.env.CMA_DESIGN_EVIDENCE ?? '/tmp/cma-design-correction',
  use: {
    headless: true,
    baseURL,
    serviceWorkers: 'block',
    trace: 'off',
    screenshot: 'only-on-failure',
    launchOptions: { executablePath: process.env.CMA_E2E_BROWSER_PATH },
  },
});
