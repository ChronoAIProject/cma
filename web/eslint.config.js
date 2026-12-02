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
import { noWireEnumInUi } from './scripts/no-wire-enum-in-ui.mjs';

const manualFieldAria = 'JSXAttribute[name.name=/^aria-(invalid|describedby)$/]';
const fieldBindingMessage = 'Spread the FormField binding onto the validated control.';
const appSource = 'src/**/*.{js,jsx,mjs,cjs,ts,tsx,mts,cts}';
const layerSource = (layer) => appSource.replace('src/', `src/${layer}/`);
const importBoundaries = [
  {
    layer: 'ui',
    restriction: {
      regex: '^react-aria-components(?:/|$)',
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
      importNames: ['useQuery'],
      message: 'Define the query in src/data and import its hook.',
    },
  },
];

function restrictImports(files, boundaries, ignores = []) {
  return {
    files,
    ignores,
    rules: {
      'no-restricted-imports': [
        'error',
        { patterns: boundaries.map(({ restriction }) => restriction) },
      ],
    },
  };
}

const uiContracts = {
  rules: {
    'no-wire-enum-in-ui': noWireEnumInUi,
    ...migrationRules,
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

// Add source globs here when a business directory has adopted the shared primitives.
const migratedDirectoryFiles = [];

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
  {
    ...jsxA11y.flatConfigs.recommended,
    // Add each directory when its components satisfy the accessibility rules.
    files: ['src/ui/actions/**/*.{jsx,tsx}'],
  },
  {
    files: [layerSource('data')],
    extends: query.configs['flat/recommended'],
  },
  restrictImports(
    [appSource],
    importBoundaries,
    importBoundaries.map(({ layer }) => layerSource(layer)),
  ),
  // Flat config replaces rule options on overlap. Keep the other boundaries
  // in scope when granting each implementation layer its own import.
  ...importBoundaries.map(({ layer }) =>
    restrictImports(
      [layerSource(layer)],
      importBoundaries.filter((boundary) => boundary.layer !== layer),
    ),
  ),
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
  ...migratedDirectoryConfig(migratedDirectoryFiles),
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
    files: actionEntries.map(({ source }) => source),
    plugins: { cma: { rules: { 'require-action-handle': requireActionHandle } } },
    rules: { 'cma/require-action-handle': 'error' },
  },
);
