import { mkdtempSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { fileURLToPath } from 'node:url';
import { defineConfig } from '@playwright/test';
import { browserProjects } from './browser-projects';

const preview = new URL(process.env.CMA_AGENT_V2_PREVIEW_URL ?? 'http://127.0.0.1:4359');
if (
  preview.protocol !== 'http:' ||
  !['127.0.0.1', 'localhost'].includes(preview.hostname) ||
  preview.username ||
  preview.password ||
  preview.pathname !== '/' ||
  preview.search ||
  preview.hash
)
  throw new Error('Agent transport browser checks require a loopback preview.');
const port = Number(preview.port) || 80;
const baseURL = `http://127.0.0.1:${port}`;
process.env.PLAYWRIGHT_NO_COPY_PROMPT = '1';
export default defineConfig({
  projects: browserProjects(),
  testDir: '.',
  testMatch: [
    'agent-v2.check.ts',
    'reply-order.check.ts',
    'reply-order-history.check.ts',
    'agent-admission-recovery.check.ts',
    'agent-detail-recovery.check.ts',
    'agent-draft-binding.check.ts',
    'agent-attachment-preview.check.ts',
    'agent-draft-identity-refresh.check.ts',
    'agent-v2-cjk.check.ts',
    'agent-v2-tool-exit-codes.check.ts',
    'agent-code-copy.check.ts',
    'agent-active-turn.check.ts',
    'answer-feedback-focus.check.ts',
    'agent-session-reads.check.ts',
    'answer-preview-links.check.ts',
    'contextual-suggestions.check.ts',
    'agent-v2-queued.check.ts',
    'agent-input-axis.check.ts',
    'agent-v2-queued-edit.check.ts',
    'agent-queued-draft-persistence.check.ts',
    'agent-v2-composer.check.ts',
    'agent-composer-autogrow.check.ts',
    'agent-composer-stop-layout.check.ts',
    'agent-concrete-models.check.ts',
    'agent-v2-attachment-copy.check.ts',
    'agent-v2-attachment-names.check.ts',
    'agent-deferred-send.check.ts',
    'agent-connection-retry.check.ts',
    'agent-terminal-recovery.check.ts',
    'agent-stop-status.check.ts',
    'agent-receipt-error.check.ts',
    'agent-history-export.check.ts',
    'agent-reading-position.check.ts',
    'agent-partial-reply.check.ts',
    'agent-short-viewport.check.ts',
    'agent-recovery-consistency.check.ts',
    'agent-navigation-focus.check.ts',
    'agent-tree-keyboard.check.ts',
    'navigation-tree.check.ts',
    'migration/s3s-02.check.ts',
    'migration/s2b-10d.check.ts',
    'assistant-avatar.check.ts',
    'agent-computer-close-focus.check.ts',
    'file-preview.check.ts',
    'file-rename.check.ts',
    'file-create-form.check.ts',
    'file-upload-recovery.check.ts',
  ],
  workers: 1,
  retries: 0,
  forbidOnly: true,
  timeout: 30_000,
  reporter: 'list',
  outputDir:
    process.env.CMA_AGENT_V2_OUTPUT_DIR ?? mkdtempSync(join(tmpdir(), 'cma-agent-v2-browser-')),
  webServer: {
    cwd: fileURLToPath(new URL('..', import.meta.url)),
    command: `node node_modules/vite/bin/vite.js preview --host 127.0.0.1 --port ${port} --strictPort`,
    url: baseURL,
    reuseExistingServer: false,
    timeout: 30_000,
  },
  use: {
    baseURL,
    trace: 'retain-on-failure',
    screenshot: 'only-on-failure',
    video: 'off',
    serviceWorkers: 'block',
  },
});
