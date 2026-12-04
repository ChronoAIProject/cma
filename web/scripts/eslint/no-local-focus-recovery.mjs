import { capabilityBoundary } from './capability-boundary.mjs';
import {
  applies,
  binding,
  domType,
  functionName,
  member,
  resolveAlias,
  unwrap,
} from './bindings.mjs';

const domElements = /^(?:[A-Z]\w*(?:Element|Document)|Element|Document|Window)$/;
const keyboardEvent = /^(keydown|keypress|keyup)$/;

function browserGlobal(context, node, names) {
  return (
    node?.type === 'Identifier' &&
    names.includes(node.name) &&
    (binding(context, node)?.defs.length ?? 0) === 0
  );
}

function browserDocument(context, node) {
  return (
    browserGlobal(context, node, ['document']) ||
    (member(node) === 'document' &&
      browserGlobal(context, resolveAlias(context, node.object), ['window']))
  );
}

function domReceiver(context, original) {
  const node = resolveAlias(context, original);
  if (!node) return false;
  if (browserGlobal(context, node, ['window']) || browserDocument(context, node)) return true;
  if (domType(context, node, domElements)) return true;
  if (node.type === 'CallExpression') {
    const callee = unwrap(node.callee);
    return (
      ['querySelector', 'getElementById', 'closest', 'querySelectorAll'].includes(member(callee)) &&
      domReceiver(context, callee.object)
    );
  }
  return false;
}

function method(context, call) {
  const callee = resolveAlias(context, call.callee);
  if (callee?.type === 'MemberExpression') return callee;
  if (
    callee?.type === 'CallExpression' &&
    member(callee.callee) === 'bind' &&
    callee.callee.object.type === 'MemberExpression'
  )
    return callee.callee.object;
}

export default {
  meta: {
    type: 'problem',
    schema: [
      {
        type: 'object',
        required: ['entries'],
        properties: {
          entries: { type: 'array', items: { type: ['string', 'null'] } },
          exceptions: { type: 'array', items: { type: 'object' } },
        },
        additionalProperties: false,
      },
    ],
    messages: {
      focus: 'Use useFocusRecovery for focus handoffs in this surface.',
      keyboard: 'Use the shared focus owner for document or window keyboard listeners.',
      stale: 'Remove the unused focus exception for {{entry}} ({{symbol}}).',
    },
  },
  create(context) {
    const { entries = [undefined], exceptions = [] } = context.options[0] ?? {};
    const allowances = exceptions.flatMap(({ entry, sites }) =>
      sites.map((site) => ({ entry, ...site, used: 0 })),
    );
    const boundary = capabilityBoundary(context, 'focus');
    function inScope(node) {
      return applies(
        context,
        node,
        entries.map((entry) => entry ?? undefined),
      );
    }
    function checkReference(node) {
      if (inScope(node) && boundary.violation(node)) context.report({ node, messageId: 'focus' });
    }
    return {
      Identifier: checkReference,
      MemberExpression: checkReference,
      ImportExpression: checkReference,
      CallExpression(node) {
        if (!inScope(node)) return;
        if (boundary.violation(node)) {
          context.report({ node, messageId: 'focus' });
          return;
        }
        const callee = method(context, node);
        const name = member(callee);
        const receiver = callee?.object;
        let symbol;
        if (name === 'focus' && domReceiver(context, receiver)) symbol = 'focus';
        if (
          name === 'addEventListener' &&
          (browserGlobal(context, resolveAlias(context, receiver), ['window']) ||
            browserDocument(context, resolveAlias(context, receiver)) ||
            domType(context, receiver, /^(Window|Document)$/))
        ) {
          const event = resolveAlias(context, node.arguments[0]);
          if (event?.type === 'Literal' && keyboardEvent.test(event.value))
            symbol = `addEventListener:${event.value}`;
        }
        if (!symbol) return;
        const ancestorNames = context.sourceCode.getAncestors(node).map(functionName);
        const allowance = allowances.find(
          (item) => item.symbol === symbol && ancestorNames.includes(item.entry),
        );
        if (allowance && ++allowance.used <= allowance.count) return;
        context.report({ node, messageId: symbol === 'focus' ? 'focus' : 'keyboard' });
      },
      'Program:exit'(node) {
        for (const { used, count, entry, symbol } of allowances)
          if (used < count) context.report({ node, messageId: 'stale', data: { entry, symbol } });
      },
    };
  },
};
