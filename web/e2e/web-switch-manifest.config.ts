import { mkdtempSync, rmSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { defineConfig } from '@playwright/test';
import base from './build-identity.config';

const output = mkdtempSync(join(tmpdir(), 'cma-switch-manifest-build-'));
process.once('exit', () => rmSync(output, { recursive: true, force: true }));
const quotedOutput = "'" + output.replaceAll("'", "'\\''") + "'";
const baseURL = 'http://127.0.0.1:4361';

export default defineConfig({
  ...base,
  testMatch: 'web-switch-manifest.check.ts',
  use: { ...base.use, baseURL },
  webServer: {
    command: `npm run build -- --outDir ${quotedOutput} && npm run preview -- --outDir ${quotedOutput} --host 127.0.0.1 --port 4361 --strictPort`,
    url: baseURL,
    timeout: 120_000,
    reuseExistingServer: false,
    env: {
      VITE_WEB_SWITCH_MANIFEST_ENABLED: 'true',
      VITE_SAVED_DOCUMENT_EXPORT_ENABLED: 'true',
      VITE_DENIED_AGENT_HOME_ENABLED: 'false',
    },
  },
});
