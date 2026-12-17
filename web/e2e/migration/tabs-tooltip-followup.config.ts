import { fileURLToPath } from 'node:url';
import { defineConfig } from '@playwright/test';

export default defineConfig({
  testDir: '.',
  testMatch: 'tabs-tooltip-followup.check.ts',
  workers: 1,
  forbidOnly: true,
  webServer: {
    command: 'npm run dev:fixtures -- --host 127.0.0.1 --port 5515 --strictPort',
    cwd: fileURLToPath(new URL('../../', import.meta.url)),
    url: 'http://127.0.0.1:5515',
    reuseExistingServer: false,
  },
  use: {
    baseURL: 'http://127.0.0.1:5515',
    launchOptions: { executablePath: process.env.CMA_E2E_BROWSER_PATH },
  },
});
