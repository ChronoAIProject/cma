import { mkdtempSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { defineConfig } from '@playwright/test';
import { browserProjects } from './browser-projects';

const preview = new URL(process.env.CMA_UI_PRIMITIVES_PREVIEW_URL ?? 'http://127.0.0.1:4698');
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
  throw new Error('UI primitive checks require a loopback preview port.');

export default defineConfig({
  projects: browserProjects(),
  testDir: '.',
  testMatch: [
    'focus-recovery.check.ts',
    'focus-recovery-pages.check.ts',
    'agents-inventory-accessibility.check.ts',
    'artifacts-settings-focus.check.ts',
    'account-session-continuity.check.ts',
    'documents-unsaved.check.ts',
    'migration/*.check.ts',
  ],
  // Source fixtures run on Vite in their own browser projects.
  testIgnore: [
    'migration/s2a-02.check.ts',
    'migration/s2a-03.check.ts',
    'migration/s3f-06.check.ts',
    'migration/tabs-tooltip-followup.check.ts',
  ],
  // Balance the larger spec matrices across two browsers sharing one preview.
  workers: 2,
  fullyParallel: true,
  retries: 0,
  forbidOnly: true,
  timeout: 30_000,
  reporter: [['list'], ['./ui-primitive-contract-reporter.mjs']],
  outputDir:
    process.env.CMA_UI_PRIMITIVES_EVIDENCE_DIR ?? mkdtempSync(join(tmpdir(), 'cma-ui-primitives-')),
  webServer: {
    command: `npm run preview -- --host ${preview.hostname} --port ${preview.port} --strictPort`,
    url: preview.origin,
    reuseExistingServer: false,
    timeout: 30_000,
  },
  use: {
    baseURL: preview.origin,
    serviceWorkers: 'block',
    trace: 'retain-on-failure',
    screenshot: 'only-on-failure',
  },
});
