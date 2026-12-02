import { fileURLToPath } from 'node:url';
import { defineConfig } from '@playwright/test';
import { browserProjects } from './browser-projects';

const baseURL = 'http://127.0.0.1:5526';
export default defineConfig({
  projects: browserProjects(),
  testDir: '.',
  testMatch: 'migration/s3f-06.check.ts',
  workers: 1,
  retries: 0,
  forbidOnly: true,
  outputDir: fileURLToPath(new URL('../../api/target/event-worker-form/browser', import.meta.url)),
  webServer: {
    command: 'npm run dev:fixtures -- --host 127.0.0.1 --port 5526 --strictPort',
    url: baseURL,
    reuseExistingServer: false,
  },
  use: { baseURL },
});
