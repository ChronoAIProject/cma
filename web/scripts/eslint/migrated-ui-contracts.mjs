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
      return visitors(context.sourceCode, (node) =>
        context.report({ node, messageId: 'usePrimitive' }),
      );
    },
  };
}

export const migrationRules = {
  'no-local-abort-controller': rule(
    'Use the cancellation signal supplied by the shared data layer.',
    (sourceCode, report) => ({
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
    }),
  ),
  'no-local-visibility-change': rule(
    'Use the shared data layer for refresh on visibility changes.',
    (_sourceCode, report) => ({
      CallExpression(node) {
        const callee = node.callee;
        const method =
          callee.type === 'MemberExpression'
            ? propertyName(callee.property, callee.computed)
            : callee.name;
        if (
          (method === 'addEventListener' || method === 'removeEventListener') &&
          staticString(node.arguments[0]) === 'visibilitychange'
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

export function migratedDirectoryConfig(files) {
  // An empty files array is invalid in ESLint flat config.
  if (!files.length) return [];
  return [
    {
      files,
      ignores: ['src/test/**', '**/*.test.*'],
      rules: {
        'ui-contracts/no-local-focus-recovery': 'error',
        'ui-contracts/no-local-abort-controller': 'error',
        'ui-contracts/no-local-visibility-change': 'error',
        'ui-contracts/no-direct-browser-storage': 'error',
        'ui-contracts/no-local-status-role': 'error',
      },
    },
  ];
}
