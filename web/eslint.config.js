import { URL } from 'node:url';
import js from '@eslint/js';
import query from '@tanstack/eslint-plugin-query';
import jsxA11y from 'eslint-plugin-jsx-a11y';
import globals from 'globals';
import tseslint from 'typescript-eslint';
import reactHooks from 'eslint-plugin-react-hooks';
import requireActionHandle from './scripts/eslint/require-action-handle.mjs';
import noBareFetch from './scripts/eslint/no-bare-fetch.mjs';
import noDirectHistory from './scripts/eslint/no-direct-history.mjs';
import noLocalFocusRecovery from './scripts/eslint/no-local-focus-recovery.mjs';
import noAdHocLiveRegion from './scripts/eslint/no-ad-hoc-live-region.mjs';
import { guardConfig } from './scripts/ui-contracts/inventory.mjs';
import {
  migrationRules,
  migratedDirectoryConfig,
} from './scripts/eslint/migrated-ui-contracts.mjs';
import { noRestrictedDynamicImports } from './scripts/eslint/migration-dynamic-imports.mjs';
import { loadMigrationCoverage } from './scripts/ui-contracts/load.mjs';
import { noWireEnumInUi } from './scripts/no-wire-enum-in-ui.mjs';

const manualFieldAria = 'JSXAttribute[name.name=/^aria-(invalid|describedby)$/]';
const fieldBindingMessage = 'Spread the FormField binding onto the validated control.';
const appSource = 'src/**/*.{js,jsx,mjs,cjs,ts,tsx,mts,cts}';
const layerSource = (layer) => appSource.replace('src/', `src/${layer}/`);
const importBoundaries = [
  {
    layer: 'ui',
    restriction: {
      regex: '^(?:react-aria|react-aria-components|@react-aria/live-announcer)(?:/|$)',
      message: 'Use the shared components from src/ui.',
    },
  },
  {
    layer: 'state',
    restriction: {
      regex: '^zustand(?:/|$)',
      message: 'Use the shared stores from src/state.',
    },
  },
  {
    layer: 'data',
    restriction: {
      regex: '^@tanstack/react-query(?:/|$)',
      message: 'Use a data-layer adapter from src/data.',
    },
  },
  {
    layer: 'form',
    restriction: {
      regex: '^react-hook-form(?:/|$)',
      message: 'Use React Hook Form in an approved form owner or shared form adapter.',
    },
  },
];
const formOwners = [
  'src/ui/forms/**/*.{ts,tsx}',
  'src/trigger-publisher/**/*.{ts,tsx}',
  'src/services/{studio/session.ts,channelForm/**/*.{ts,tsx}}',
  'src/connections/{ConnectionWizard*,RepositoryConnectionRepair*,GithubScopeAssessment*}.{ts,tsx}',
  'src/bots/{BotCreate*,BotPolicy*}.{ts,tsx}',
  'src/profiles/{ChoiceGroup*,validation*,pickers/**/*}.{ts,tsx}',
  'src/operator/{PlatformSettings*,SettingsFields*,settingsDraft*,settingsEditors*,settingsInventory*,SettingCard*,OwnerPolicyFields*,ValidatedNumberInput*,SpendControls*,SpendField*,SpendPolicyLists*,SpendStatus*,spendAvailability*,spendBudget*,spendValidation*}.{ts,tsx}',
];
const queryProviderWiring = ['src/App.tsx', 'src/test/query.tsx'];

function withoutBoundary(layer) {
  return importBoundaries.filter((boundary) => boundary.layer !== layer);
}

function restrictImports(files, boundaries) {
  const patterns = boundaries.map(({ restriction }) => restriction);
  return {
    files,
    rules: {
      'no-restricted-imports': ['error', { patterns }],
      'ui-contracts/no-restricted-dynamic-imports': ['error', patterns],
    },
  };
}

const uiContracts = {
  rules: {
    'no-wire-enum-in-ui': noWireEnumInUi,
    'no-bare-fetch': noBareFetch,
    'no-direct-history': noDirectHistory,
    ...migrationRules,
    'no-restricted-dynamic-imports': noRestrictedDynamicImports,
    'no-local-focus-recovery': noLocalFocusRecovery,
    'require-action-handle': requireActionHandle,
    'no-ad-hoc-live-region': noAdHocLiveRegion,
  },
};

const migrationCoverage = loadMigrationCoverage(new URL('./', import.meta.url));

// Keep completed scopes explicit so a higher count cannot turn off a lint rule.
const lockedDirectories = {
  'no-local-focus-recovery': [
    'api',
    'api-client',
    'assets',
    'bots',
    'brand',
    'character',
    'connections',
    'documents',
    'landing',
    'preparation',
    'profile',
    'public',
    'resources',
    'theme',
    'trigger-publisher',
    'vocabulary',
  ],
  'no-local-status-role': [
    'api',
    'api-client',
    'assets',
    'auth',
    'bots',
    'brand',
    'character',
    'connections',
    'documents',
    'landing',
    'preparation',
    'profile',
    'public',
    'routing',
    'theme',
    'trigger-publisher',
    'vocabulary',
  ],
  'no-local-abort-controller': [
    'assets',
    'bots',
    'brand',
    'character',
    'documents',
    'landing',
    'operator',
    'preparation',
    'profile',
    'routing',
    'theme',
    'trigger-publisher',
    'usage',
    'vocabulary',
  ],
  'no-local-visibility-change': [
    'api',
    'api-client',
    'assets',
    'bots',
    'connections',
    'documents',
    'operator',
    'preparation',
    'profile',
    'profiles',
    'public',
    'routing',
    'services',
    'theme',
    'trigger-publisher',
    'ui',
    'usage',
    'vocabulary',
  ],
  'no-direct-browser-storage': [
    'agent',
    'api',
    'api-client',
    'assets',
    'auth',
    'bots',
    'brand',
    'character',
    'connections',
    'documents',
    'landing',
    'operator',
    'preparation',
    'profile',
    'profiles',
    'public',
    'resources',
    'routing',
    'services',
    'shell',
    'theme',
    'trigger-publisher',
    'ui',
    'usage',
    'vocabulary',
  ],
};

const completedDirectoryRules = Object.entries(lockedDirectories).map(([rule, directories]) => ({
  files: directories.map((directory) => `src/${directory}/**/*.{ts,tsx}`),
  ignores: [
    '**/*.test.*',
    '**/*test-support*',
    'src/agent/controller.ts',
    'src/agent/transport/**',
  ],
  ...(['no-local-focus-recovery', 'no-local-abort-controller'].includes(rule) && {
    languageOptions: { parserOptions: { projectService: true } },
  }),
  rules: { [`ui-contracts/${rule}`]: 'error' },
}));

export default tseslint.config(
  { ignores: ['dist', 'node_modules', 'coverage'] },
  js.configs.recommended,
  ...tseslint.configs.recommended,
  { plugins: { 'ui-contracts': uiContracts } },
  {
    /*
     * Build-time scripts run in node, and the callbacks they hand to a browser
     * run in a browser — `page.evaluate` bodies are serialised and executed
     * there, so both sets of globals are genuinely in scope in one file.
     */
    files: ['scripts/**/*.mjs', 'e2e/owner-timing/**/*.mjs'],
    languageOptions: {
      ecmaVersion: 2022,
      globals: { ...globals.node, ...globals.browser },
    },
  },
  {
    files: ['public/browser-telemetry.js'],
    languageOptions: { ecmaVersion: 2022, globals: globals.browser },
  },
  {
    files: ['**/*.{ts,tsx}'],
    languageOptions: {
      ecmaVersion: 2022,
      globals: globals.browser,
    },
    plugins: { 'react-hooks': reactHooks },
    rules: {
      ...reactHooks.configs.recommended.rules,
    },
  },
  ...migrationCoverage.flatMap(({ files, rules }) => [
    ...(rules.includes('accessibility') ? [{ ...jsxA11y.flatConfigs.recommended, files }] : []),
    ...migratedDirectoryConfig(files, rules),
  ]),
  {
    files: [layerSource('data')],
    extends: query.configs['flat/recommended'],
  },
  {
    files: ['src/data/**/*.{ts,tsx}'],
    languageOptions: { parserOptions: { projectService: true } },
  },
  restrictImports([appSource], importBoundaries),
  { files: [appSource], rules: { 'ui-contracts/no-bare-fetch': 'error' } },
  {
    files: [appSource],
    ignores: [
      'src/routing/history.ts',
      // Tests put the browser where a reader would be.
      'src/test/**',
      '**/*.{test,fixture,testFixture}.*',
      // The component catalogue is a page of its own, without the application or its router.
      'src/dev-catalogue/main.tsx',
    ],
    rules: { 'ui-contracts/no-direct-history': 'error' },
  },
  {
    files: [appSource],
    ignores: ['src/api-client/**', '**/*.test.*'],
    rules: {
      '@typescript-eslint/no-restricted-imports': [
        'error',
        { patterns: ['**/api-client', '**/api-client.*', '@cma/client/*'] },
      ],
    },
  },
  {
    files: [layerSource('api-client/tests')],
    ignores: ['src/api-client/tests/instances.test.ts'],
    rules: {
      '@typescript-eslint/no-restricted-imports': [
        'error',
        { patterns: ['**/api/rest', '**/api/rest.*'] },
      ],
    },
  },
  // Flat config replaces rule options on overlap, so preserve the other restrictions.
  ...['ui', 'state', 'data'].map((layer) =>
    restrictImports([layerSource(layer)], withoutBoundary(layer)),
  ),
  restrictImports(formOwners, withoutBoundary('form')),
  restrictImports(
    [formOwners[0]],
    withoutBoundary('form').filter(({ layer }) => layer !== 'ui'),
  ),
  // The root and test harness mount the existing query provider.
  restrictImports(queryProviderWiring, [
    ...withoutBoundary('data'),
    {
      restriction: {
        regex: '^@tanstack/react-query$',
        allowImportNames: ['QueryClientProvider'],
        message: 'Use a data-layer adapter from src/data.',
      },
    },
    {
      restriction: {
        regex: '^@tanstack/react-query/',
        message: 'Use a data-layer adapter from src/data.',
      },
    },
  ]),
  {
    files: ['src/trigger-publisher/{ContentSteps,InlineTargetStep,Placements,ProfilePicker}.tsx'],
    rules: {
      'no-restricted-syntax': [
        'error',
        { selector: manualFieldAria, message: fieldBindingMessage },
      ],
    },
  },
  {
    files: ['src/services/studio/FieldControls.tsx'],
    rules: {
      'no-restricted-syntax': [
        'error',
        {
          selector: `FunctionDeclaration[id.name=/^(TextField|NumberField|Choice|Toggle)$/] ${manualFieldAria}`,
          message: fieldBindingMessage,
        },
      ],
    },
  },
  ...guardConfig('focus'),
  ...guardConfig('action'),
  ...guardConfig('live'),
  ...completedDirectoryRules,
  {
    files: [
      'src/agent/StreamEntry.tsx',
      'src/operator/SandboxDetail.tsx',
      'src/operator/AutoPauseControls.tsx',
      'src/profiles/marketplace/RevisionContents.tsx',
      'src/trigger-publisher/InlineTarget*.tsx',
      'src/usage/metrics/MetricSummary.tsx',
    ],
    languageOptions: { parserOptions: { projectService: true } },
    rules: { 'ui-contracts/no-wire-enum-in-ui': 'error' },
  },
);
