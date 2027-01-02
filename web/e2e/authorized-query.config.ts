import { defineConfig } from '@playwright/test';
import { fileURLToPath } from 'node:url';

const origin = 'http://127.0.0.1:4692';
const outDir = 'node_modules/.cache/authorized-query-preview';

export default defineConfig({
  testDir: '.',
  testMatch: [
    'authorized-query.check.ts',
    'bot-query-identity.check.ts',
    'agents-inventory-accessibility.check.ts',
    'resource-query-identity.check.ts',
  ],
  workers: 1,
  retries: 0,
  forbidOnly: true,
  reporter: 'list',
  outputDir: '../node_modules/.cache/authorized-query-browser',
  webServer: {
    command:
      `npm run build -- --config e2e/authorized-query.vite.mjs --outDir ${outDir} && ` +
      `npm run preview -- --outDir ${outDir} --host 127.0.0.1 --port 4692 --strictPort`,
    cwd: fileURLToPath(new URL('../', import.meta.url)),
    url: origin,
    timeout: 180_000,
    reuseExistingServer: false,
  },
  use: {
    baseURL: origin,
    browserName: 'chromium',
    serviceWorkers: 'block',
    launchOptions: { executablePath: process.env.CMA_E2E_BROWSER_PATH },
  },
});
