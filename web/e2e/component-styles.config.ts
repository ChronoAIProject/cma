import { defineConfig } from '@playwright/test';
import catalogue from './component-catalogue.config';

/** The measured styles of the shared controls, apart from the catalogue because they are required. */
export default defineConfig({ ...catalogue, testMatch: 'component-styles.check.ts' });
