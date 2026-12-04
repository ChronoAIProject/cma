import { capabilityBoundary } from './capability-boundary.mjs';
import { getStaticValue } from '@eslint-community/eslint-utils';

const browserGlobals = new Set(['window', 'self', 'globalThis']);
const storageNames = new Set(['localStorage', 'sessionStorage']);

function staticString(node) {
  if (node?.type === 'Literal' && typeof node.value === 'string') return node.value;
  if (node?.type === 'TemplateLiteral' && node.expressions.length === 0)
    return node.quasis[0].value.cooked;
}

function propertyName(property, computed) {
  if (!computed && property.type === 'Identifier') return property.name;
  return staticString(property);
}

function isBrowserGlobal(sourceCode, node) {
  return (
    node.type === 'Identifier' &&
    browserGlobals.has(node.name) &&
    sourceCode.isGlobalReference(node)
  );
}

function rule(message, visitors) {
  return {
    meta: { type: 'problem', schema: [], messages: { usePrimitive: message } },
    create(context) {
      return visitors(
        context.sourceCode,
        (node) => context.report({ node, messageId: 'usePrimitive' }),
        context,
      );
    },
  };
}

export const migrationRules = {
  'no-local-abort-controller': rule(
    'Use the cancellation signal supplied by the shared data layer.',
    (sourceCode, report, context) => {
      const boundary = capabilityBoundary(context, 'abortController');
      const wrapper = (node) => {
        if (boundary.violation(node)) report(node);
      };
      return {
        CallExpression: wrapper,
        Identifier: wrapper,
        MemberExpression: wrapper,
        ImportExpression: wrapper,
        NewExpression(node) {
          const callee = node.callee;
          if (
            (callee.type === 'Identifier' &&
              callee.name === 'AbortController' &&
              sourceCode.isGlobalReference(callee)) ||
            (callee.type === 'MemberExpression' &&
              isBrowserGlobal(sourceCode, callee.object) &&
              propertyName(callee.property, callee.computed) === 'AbortController')
          )
            report(node);
        },
      };
    },
  ),
  'no-local-visibility-change': rule(
    'Use the shared data layer for refresh on visibility changes.',
    (sourceCode, report) => ({
      CallExpression(node) {
        const callee = node.callee;
        const event = node.arguments[0];
        const method =
          callee.type === 'MemberExpression'
            ? propertyName(callee.property, callee.computed)
            : callee.name;
        if (
          (method === 'addEventListener' || method === 'removeEventListener') &&
          event &&
          getStaticValue(event, sourceCode.getScope(node))?.value === 'visibilitychange'
        )
          report(node);
      },
      MemberExpression(node) {
        if (propertyName(node.property, node.computed) === 'onvisibilitychange') report(node);
      },
    }),
  ),
  'no-direct-browser-storage': rule(
    'Read and write browser storage through the shared state layer.',
    (sourceCode, report) => ({
      Identifier(node) {
        if (storageNames.has(node.name) && sourceCode.isGlobalReference(node)) report(node);
      },
      MemberExpression(node) {
        if (
          isBrowserGlobal(sourceCode, node.object) &&
          storageNames.has(propertyName(node.property, node.computed))
        )
          report(node);
      },
      VariableDeclarator(node) {
        if (
          node.id.type !== 'ObjectPattern' ||
          !node.init ||
          !isBrowserGlobal(sourceCode, node.init)
        )
          return;
        for (const property of node.id.properties) {
          if (
            property.type === 'Property' &&
            storageNames.has(propertyName(property.key, property.computed))
          )
            report(property);
        }
      },
    }),
  ),
  'no-local-status-role': rule(
    'Use the shared async status or announcement primitive for status messages.',
    (_sourceCode, report) => ({
      JSXAttribute(node) {
        if (node.name.name !== 'role') return;
        const value = node.value;
        const expression = value?.type === 'JSXExpressionContainer' ? value.expression : value;
        if (staticString(expression)?.split(/\s+/).includes('status')) report(node);
      },
    }),
  ),
};

const primitiveRules = {
  focus: ['no-local-focus-recovery'],
  data: ['no-local-abort-controller', 'no-local-visibility-change'],
  state: ['no-direct-browser-storage'],
  status: ['no-local-status-role'],
};

export function migratedDirectoryConfig(files, categories = Object.keys(primitiveRules)) {
  const names = categories.flatMap((category) => primitiveRules[category] ?? []);
  if (!files.length || !names.length) return [];
  return [
    {
      files,
      ignores: ['src/test/**', '**/*.test.*'],
      ...(categories.some((category) => category === 'focus' || category === 'data') && {
        languageOptions: { parserOptions: { projectService: true } },
      }),
      rules: Object.fromEntries(names.map((name) => [`ui-contracts/${name}`, 'error'])),
    },
  ];
}
