import { mkdtempSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { defineConfig } from '@playwright/test';
import { browserProjects } from './browser-projects';

const preview = new URL(
  process.env.CMA_SANDBOX_ACCESS_MOBILE_PREVIEW_URL ?? 'http://127.0.0.1:4686',
);
if (
  preview.protocol !== 'http:' ||
  !['127.0.0.1', 'localhost'].includes(preview.hostname) ||
  !preview.port ||
  preview.username ||
  preview.password ||
  preview.pathname !== '/' ||
  preview.search ||
  preview.hash
)
  throw new Error('Sandbox Access mobile checks require a loopback preview port.');

process.env.PLAYWRIGHT_NO_COPY_PROMPT = '1';
export default defineConfig({
  projects: browserProjects(),
  testDir: '.',
  testMatch: ['sandbox-access-mobile.check.ts'],
  workers: 1,
  retries: 0,
  forbidOnly: true,
  timeout: 30_000,
  reporter: 'list',
  outputDir:
    process.env.CMA_SANDBOX_ACCESS_MOBILE_EVIDENCE_DIR ??
    mkdtempSync(join(tmpdir(), 'cma-sandbox-access-mobile-')),
  webServer: {
    command: `npm run preview -- --host ${preview.hostname} --port ${preview.port} --strictPort`,
    url: preview.origin,
    reuseExistingServer: false,
    timeout: 30_000,
  },
  use: {
    baseURL: preview.origin,
    serviceWorkers: 'block',
    trace: 'off',
    video: 'off',
    screenshot: 'only-on-failure',
  },
});
