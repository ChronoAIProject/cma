import { defineConfig } from '@playwright/test';

const baseURL = 'http://127.0.0.1:4712';
const evidence = process.env.CMA_FE_2B_EVIDENCE_DIR;
if (!evidence) throw new Error('Set CMA_FE_2B_EVIDENCE_DIR to the local evidence directory.');

const desktop = { width: 1440, height: 900 };
const mobile = { width: 390, height: 844 };
const mobileCases = /\b390\b/;

export default defineConfig({
  testDir: '.',
  testMatch: ['wave2-environment.check.ts', 'wave2-environment-states.check.ts'],
  outputDir: evidence,
  workers: 1,
  timeout: 60_000,
  reporter: 'list',
  projects: [
    {
      name: 'desktop',
      grepInvert: mobileCases,
      use: { viewport: desktop, video: { mode: 'on', size: desktop } },
    },
    {
      name: 'mobile',
      grep: mobileCases,
      use: { viewport: mobile, video: { mode: 'on', size: mobile } },
    },
  ],
  use: {
    baseURL,
    browserName: 'chromium',
    headless: true,
    deviceScaleFactor: 1,
    serviceWorkers: 'block',
  },
  webServer: {
    command: 'npm run dev:fixtures -- --host 127.0.0.1 --port 4712 --strictPort',
    url: baseURL,
    reuseExistingServer: false,
  },
});
