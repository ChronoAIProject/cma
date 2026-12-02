import { fileURLToPath } from 'node:url';
import { defineConfig } from '@playwright/test';

export default defineConfig({
  testDir: '.',
  testMatch: 's2a-03.check.ts',
  workers: 1,
  forbidOnly: true,
  webServer: {
    command: 'npm run dev:fixtures -- --host 127.0.0.1 --port 5511 --strictPort',
    cwd: fileURLToPath(new URL('../../', import.meta.url)),
    url: 'http://127.0.0.1:5511',
    reuseExistingServer: false,
  },
  use: {
    baseURL: 'http://127.0.0.1:5511',
    contextOptions: { reducedMotion: 'reduce' },
    launchOptions: { executablePath: process.env.CMA_E2E_BROWSER_PATH },
  },
});
