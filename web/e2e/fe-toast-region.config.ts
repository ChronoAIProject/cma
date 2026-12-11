import { defineConfig } from '@playwright/test';
import provenance from './provenance.config';

export default defineConfig({
  ...provenance,
  testMatch: ['fe-toast-region.check.ts'],
  workers: 1,
  timeout: 60_000,
  outputDir: process.env.CMA_FE1A_EVIDENCE ?? provenance.outputDir,
  use: { ...provenance.use, video: 'on', headless: true },
});
