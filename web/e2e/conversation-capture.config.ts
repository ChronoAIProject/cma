import { defineConfig } from '@playwright/test';
import base from './agent-v2.config';

export default defineConfig({
  ...base,
  testMatch: 'conversation-capture.check.ts',
  timeout: 60_000,
  workers: 2,
  reporter: [
    ['list'],
    ['json', { outputFile: process.env.CMA_AGENT_V2_OUTPUT_DIR + '/results.json' }],
  ],
  use: { ...base.use, trace: 'off' },
});
