import { defineConfig } from '@playwright/test';
import provenance from '../provenance.config';

export default defineConfig({
  ...provenance,
  testMatch: 's3s-05.check.ts',
});
