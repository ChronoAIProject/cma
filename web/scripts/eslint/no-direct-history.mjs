import { binding, member, resolveAlias, unwrap } from './bindings.mjs';

const hosts = new Set(['window', 'globalThis', 'self']);
const events = new Set(['popstate', 'hashchange']);
const handlers = new Set(['onpopstate', 'onhashchange']);
const writers = new Set(['pushState', 'replaceState']);

export default {
  meta: {
    type: 'problem',
    schema: [],
    messages: {
      history:
        'Use the router from src/routing. Only src/routing/history.ts touches the browser history.',
      listener: 'Use the router from src/routing. It reports each change of the address.',
    },
  },
  create(context) {
    const isGlobal = (node, names) =>
      node?.type === 'Identifier' && names.has(node.name) && !binding(context, node)?.defs.length;
    const isWindow = (node) => isGlobal(resolveAlias(context, node), hosts);
    const isHistory = (original) => {
      const node = unwrap(original);
      return (
        isGlobal(node, new Set(['history'])) ||
        (member(node) === 'history' && isWindow(node.object))
      );
    };
    const report = (node, messageId) => context.report({ node, messageId });
    return {
      Identifier(node) {
        const { parent } = node;
        const isName =
          (parent.type === 'MemberExpression' && parent.property === node && !parent.computed) ||
          (parent.type === 'Property' && parent.key === node && !parent.shorthand) ||
          parent.type.startsWith('TS') ||
          parent.type.startsWith('JSX');
        if (!isName && isHistory(node)) report(node, 'history');
      },
      MemberExpression(node) {
        const name = member(node);
        if (handlers.has(name) && isWindow(node.object)) report(node, 'listener');
        else if (isHistory(node) || (writers.has(name) && !isHistory(node.object)))
          report(node, 'history');
      },
      'VariableDeclarator > ObjectPattern > Property'(node) {
        const { parent: pattern } = node;
        if (node.key.name === 'history' && isWindow(pattern.parent.init)) report(node, 'history');
      },
      // The name is enough: a listener can be added in a loop or through a helper.
      Literal(node) {
        if (events.has(node.value)) report(node, 'listener');
      },
    };
  },
};
