import { defineConfig } from '@playwright/test';
import provenance from './provenance.config';

export default defineConfig({
  ...provenance,
  testMatch: ['fe-toast-region.check.ts'],
  workers: 1,
  timeout: 60_000,
  outputDir: process.env.CMA_FE1A_EVIDENCE ?? provenance.outputDir,
  projects: [
    { name: 'desktop', size: { width: 1440, height: 900 } },
    { name: 'mobile', size: { width: 390, height: 844 } },
  ].map(({ name, size }) => ({
    name,
    grep: new RegExp(`\\b${size.width}\\b`),
    use: { viewport: size, video: { mode: 'on', size } },
  })),
  use: { ...provenance.use, headless: true },
});
