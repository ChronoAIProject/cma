import { defineConfig } from '@playwright/test';
import provenance from './provenance.config';
export default defineConfig({
  ...provenance,
  testMatch: [
    'shared-inventory.check.ts',
    'shared-inventory-retry.check.ts',
    'shared-sidebar.check.ts',
  ],
  timeout: 60_000,
});
