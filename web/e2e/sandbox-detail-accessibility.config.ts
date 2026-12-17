import { defineConfig } from '@playwright/test';
import { browserProjects } from './browser-projects';

const baseURL = 'http://127.0.0.1:4699';

export default defineConfig({
  projects: browserProjects(),
  testDir: '.',
  testMatch: 'sandbox-detail-accessibility.check.ts',
  fullyParallel: true,
  workers: 2,
  retries: 0,
  forbidOnly: true,
  timeout: 30_000,
  reporter: 'list',
  outputDir:
    process.env.CMA_SANDBOX_A11Y_OUTPUT_DIR ?? './test-results/sandbox-detail-accessibility',
  webServer: {
    command: 'npm run preview -- --host 127.0.0.1 --port 4699 --strictPort',
    url: baseURL,
    reuseExistingServer: false,
  },
  use: {
    baseURL,
    serviceWorkers: 'block',
    trace: 'retain-on-failure',
    screenshot: 'only-on-failure',
  },
});
