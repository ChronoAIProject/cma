import { defineConfig } from '@playwright/test';
import provenance from '../provenance.config';

export default defineConfig({
  ...provenance,
  testMatch: 's2b-06.check.ts',
});
