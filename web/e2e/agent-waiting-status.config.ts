import { fileURLToPath } from 'node:url';
import { defineConfig } from '@playwright/test';
import { browserProjects } from './browser-projects';

const baseURL = 'http://127.0.0.1:4540';

export default defineConfig({
  testDir: '.',
  testMatch: 'agent-waiting-status.check.ts',
  projects: browserProjects(),
  workers: 1,
  retries: 0,
  forbidOnly: true,
  timeout: 75_000,
  outputDir: process.env.CMA_WAITING_STATUS_OUTPUT ?? 'test-results/agent-waiting-status',
  webServer: {
    cwd: fileURLToPath(new URL('..', import.meta.url)),
    command: 'node node_modules/vite/bin/vite.js preview --host 127.0.0.1 --port 4540 --strictPort',
    url: baseURL,
    reuseExistingServer: false,
  },
  use: { baseURL, headless: true, serviceWorkers: 'block' },
});
