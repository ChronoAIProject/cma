import { URL } from 'node:url';
import js from '@eslint/js';
import query from '@tanstack/eslint-plugin-query';
import jsxA11y from 'eslint-plugin-jsx-a11y';
import globals from 'globals';
import tseslint from 'typescript-eslint';
import reactHooks from 'eslint-plugin-react-hooks';
import requireActionHandle, { actionEntries } from './scripts/eslint/require-action-handle.mjs';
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
      regex: '^(?:react-aria-components|@react-aria/live-announcer)(?:/|$)',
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
  'src/services/{ChannelEditor.tsx,channelForm/**/*.{ts,tsx}}',
  'src/connections/{ConnectionWizard*,RepositoryConnectionRepair*,GithubScopeAssessment*}.{ts,tsx}',
  'src/bots/{BotCreate*,BotPolicy*}.{ts,tsx}',
  'src/profiles/{AgentProfileEditor*,EditorActions*,Field*,ChoiceGroup*,validation*,pickers/**/*,event-workers/Editor*}.{ts,tsx}',
  'src/operator/{PlatformSettings*,SettingsFields*,settingsDraft*,settingsEditors*,settingsInventory*,SettingCard*,OwnerPolicyFields*,ValidatedNumberInput*,SpendControls*,SpendField*,SpendPolicyLists*,SpendStatus*,spendAvailability*,spendBudget*,spendValidation*,DefaultProfilePicker*}.{ts,tsx}',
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
    ...migrationRules,
    'no-restricted-dynamic-imports': noRestrictedDynamicImports,
    'no-local-focus-recovery': {
      meta: {
        type: 'problem',
        schema: [],
        messages: { usePrimitive: 'Use useFocusRecovery for focus handoffs in this surface.' },
      },
      create(context) {
        return {
          CallExpression(node) {
            const callee = node.callee;
            if (callee.type !== 'MemberExpression') return;
            const member =
              !callee.computed && callee.property.type === 'Identifier'
                ? callee.property.name
                : callee.property.type === 'Literal'
                  ? callee.property.value
                  : undefined;
            const event = node.arguments[0];
            if (
              member === 'focus' ||
              (member === 'addEventListener' &&
                callee.object.type === 'Identifier' &&
                callee.object.name === 'document' &&
                event?.type === 'Literal' &&
                ['keydown', 'keypress', 'keyup'].includes(event.value))
            ) {
              context.report({ node, messageId: 'usePrimitive' });
            }
          },
        };
      },
    },
  },
};

const migrationCoverage = loadMigrationCoverage(new URL('./', import.meta.url));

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
  {
    files: ['src/operator/**/*.{ts,tsx}', 'src/usage/**/*.{ts,tsx}'],
    ignores: ['**/*.test.{ts,tsx}', '**/*test-support*'],
    rules: {
      'no-restricted-syntax': [
        'error',
        {
          selector: "NewExpression[callee.name='AbortController']",
          message: 'Use the query signal from src/data.',
        },
        {
          selector: "CallExpression[arguments.0.value='visibilitychange']",
          message: 'Use the data layer focus subscription.',
        },
        {
          selector: 'MemberExpression[object.name=/^(sessionStorage|localStorage)$/]',
          message: 'Use a storage adapter from src/state.',
        },
      ],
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
    files: ['src/services/channelForm/Fields.tsx'],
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
  {
    files: [
      'src/trigger-publisher/QuickMessageFields.tsx',
      'src/services/channelForm/Fields.tsx',
      'src/agent/files/FileExplorerControls.tsx',
      'src/agent/files/FileToolbar.tsx',
      'src/documents/DocumentComments.tsx',
      'src/documents/DocumentPage.tsx',
      'src/documents/DocumentRegistry.tsx',
      'src/documents/DocumentSaveNotice.tsx',
      'src/documents/useCommentsPanel.ts',
      'src/operator/ActivityRecords.tsx',
      'src/operator/PlatformSettings.tsx',
      'src/operator/SpendPolicyLists.tsx',
      'src/profile/PrivacyExportDialog.tsx',
      'src/resources/AgentInventory.tsx',
      'src/shell/ManagerNavigation.tsx',
      'src/shell/NavigationFilters.tsx',
    ],
    rules: { 'ui-contracts/no-local-focus-recovery': 'error' },
  },
  {
    files: [
      'src/agent/StreamEntry.tsx',
      'src/operator/SandboxDetail.tsx',
      'src/operator/AutoPauseControls.tsx',
      'src/profiles/AgentProfileEditor.tsx',
      'src/profiles/marketplace/RevisionContents.tsx',
      'src/trigger-publisher/InlineTarget*.tsx',
      'src/usage/metrics/MetricSummary.tsx',
    ],
    languageOptions: { parserOptions: { projectService: true } },
    rules: { 'ui-contracts/no-wire-enum-in-ui': 'error' },
  },
  {
    files: [
      'src/resources/**/*.{ts,tsx}',
      'src/agent/{previewRead,environment/availability}.{ts,tsx}',
    ],
    ignores: ['**/*.test.{ts,tsx}'],
    rules: {
      'no-restricted-imports': [
        'error',
        {
          patterns: [
            ...importBoundaries.map(({ restriction }) => restriction),
            {
              group: ['**/useAuthorizedRead'],
              allowTypeImports: true,
              message: 'Use the authorized resource hooks in src/data.',
            },
          ],
        },
      ],
    },
  },
  {
    files: actionEntries.map(({ source }) => source),
    plugins: { cma: { rules: { 'require-action-handle': requireActionHandle } } },
    rules: { 'cma/require-action-handle': 'error' },
  },
);
