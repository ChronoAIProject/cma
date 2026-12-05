import { defineConfig } from '@playwright/test';

const origin = 'http://127.0.0.1:4703';
const viewports = [
  { width: 375, height: 812 },
  { width: 390, height: 844 },
  { width: 1600, height: 1000 },
  { width: 768, height: 1024 },
  { width: 1280, height: 900 },
  { width: 1440, height: 900 },
];

export default defineConfig({
  testDir: '.',
  testMatch: 'screenshot-regression.check.ts',
  grep: /Signed-out landing$/,
  snapshotPathTemplate: '{testDir}/screenshot-baselines/{arg}{ext}',
  outputDir: 'test-results/screenshot-regression',
  updateSnapshots: 'none',
  forbidOnly: true,
  retries: 0,
  workers: 1,
  reporter: 'list',
  expect: {
    toHaveScreenshot: { animations: 'disabled', caret: 'hide', scale: 'css', maxDiffPixels: 0 },
  },
  projects: viewports.flatMap((viewport) =>
    (['light', 'dark'] as const).map((colorScheme) => ({
      name: `${viewport.width}-${colorScheme}`,
      use: { colorScheme, viewport },
    })),
  ),
  use: {
    baseURL: origin,
    browserName: 'chromium',
    headless: true,
    launchOptions: { executablePath: process.env.CMA_E2E_BROWSER_PATH },
    deviceScaleFactor: 1,
    locale: 'en-US',
    timezoneId: 'UTC',
    contextOptions: { reducedMotion: 'reduce' },
    serviceWorkers: 'block',
  },
  webServer: {
    command: 'npm run dev:fixtures -- --host 127.0.0.1 --port 4703 --strictPort',
    url: origin,
    reuseExistingServer: false,
    timeout: 60_000,
  },
});
