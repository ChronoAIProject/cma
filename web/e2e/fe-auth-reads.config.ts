import { fileURLToPath } from 'node:url';
import { defineConfig } from '@playwright/test';

const baseline = process.env.FE_1C_MEASUREMENT_MODE === 'baseline';
const port = baseline ? 4392 : 4391;
const baseURL = `http://127.0.0.1:${port}`;
export default defineConfig({
  testDir: '.',
  testMatch: 'fe-auth-reads.check.ts',
  workers: 1,
  retries: 0,
  forbidOnly: true,
  timeout: 750_000,
  reporter: 'list',
  outputDir: process.env.FE_1C_PLAYWRIGHT_OUTPUT ?? 'test-results/fe-auth-reads',
  webServer: {
    cwd: process.env.FE_1C_BUILD_ROOT ?? fileURLToPath(new URL('..', import.meta.url)),
    command: `node node_modules/vite/bin/vite.js preview --host 127.0.0.1 --port ${port} --strictPort`,
    url: baseURL,
    reuseExistingServer: false,
  },
  use: {
    baseURL,
    browserName: 'chromium',
    headless: true,
    viewport: { width: 1600, height: 1000 },
    trace: 'off',
    screenshot: 'off',
    launchOptions: { executablePath: process.env.CMA_E2E_BROWSER_PATH },
  },
});
