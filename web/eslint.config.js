import js from '@eslint/js';
import globals from 'globals';
import tseslint from 'typescript-eslint';
import reactHooks from 'eslint-plugin-react-hooks';
import { noWireEnumInUi } from './scripts/no-wire-enum-in-ui.mjs';
import noLocalFocusRecovery from './scripts/eslint/no-local-focus-recovery.mjs';
import requireActionHandle from './scripts/eslint/require-action-handle.mjs';
import noAdHocLiveRegion from './scripts/eslint/no-ad-hoc-live-region.mjs';
import { guardConfig } from './scripts/ui-contracts/inventory.mjs';

const manualFieldAria = 'JSXAttribute[name.name=/^aria-(invalid|describedby)$/]';
const fieldBindingMessage = 'Spread the FormField binding onto the validated control.';
const uiContracts = {
  rules: {
    'no-wire-enum-in-ui': noWireEnumInUi,
    'no-local-focus-recovery': noLocalFocusRecovery,
    'require-action-handle': requireActionHandle,
    'no-ad-hoc-live-region': noAdHocLiveRegion,
  },
};

export default tseslint.config(
  { ignores: ['dist', 'node_modules', 'coverage'] },
  js.configs.recommended,
  ...tseslint.configs.recommended,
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
  { plugins: { 'ui-contracts': uiContracts } },
  ...guardConfig('focus'),
  ...guardConfig('action'),
  ...guardConfig('live'),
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
    plugins: { 'ui-contracts': uiContracts },
    rules: { 'ui-contracts/no-wire-enum-in-ui': 'error' },
  },
);
