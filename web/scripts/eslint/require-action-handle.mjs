import inventory from '../ui-contract-inventory.json' with { type: 'json' };

export const actionEntries = inventory.filter(
  (entry) => entry.status === 'migrated' && entry.primitive === 'useAsyncAction',
);

export default {
  meta: {
    type: 'problem',
    schema: [],
    messages: {
      bypass: 'Use ActionButton for the registered async refresh entry point.',
      missing: 'The registered refresh requires an ActionButton with a shared action handle.',
    },
  },
  create(context) {
    const filename = context.filename.replaceAll('\\', '/');
    const component = actionEntries.find(({ source }) => filename.endsWith(`/${source}`))?.entry;
    let accepted = false;
    let entry;
    return {
      FunctionDeclaration(node) {
        if (node.id?.name === component) entry = node;
      },
      JSXOpeningElement(node) {
        if (!entry || !context.sourceCode.getAncestors(node).includes(entry)) return;
        const name = node.name.name;
        if (name === 'button' || name === 'Button') {
          context.report({ node, messageId: 'bypass' });
        } else if (name === 'ActionButton') {
          accepted ||= node.attributes.some(
            (attribute) =>
              attribute.type === 'JSXAttribute' &&
              attribute.name.name === 'action' &&
              attribute.value?.type === 'JSXExpressionContainer' &&
              attribute.value.expression.type !== 'JSXEmptyExpression',
          );
        }
      },
      'Program:exit'(node) {
        if (!accepted) context.report({ node: entry ?? node, messageId: 'missing' });
      },
    };
  },
};
