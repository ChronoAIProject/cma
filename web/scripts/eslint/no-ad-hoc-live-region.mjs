import { applies, binding, imported, resolveAlias } from './bindings.mjs';

const unknown = Symbol('dynamic value');

function values(context, original, seen = new Set()) {
  const node = resolveAlias(context, original);
  if (node?.type === 'ConditionalExpression') {
    if (seen.has(node)) return [unknown];
    seen.add(node);
    const possible = [
      ...values(context, node.consequent, seen),
      ...values(context, node.alternate, seen),
    ];
    seen.delete(node);
    return possible;
  }
  if (node?.type === 'Literal') return [node.value];
  if (node?.type === 'TemplateLiteral' && node.expressions.length === 0) {
    return [node.quasis[0].value.cooked];
  }
  if (
    node?.type === 'Identifier' &&
    node.name === 'undefined' &&
    !binding(context, node)?.defs.length
  )
    return [undefined];
  return [unknown];
}

function setAttributes(context, result, original, seen) {
  const node = resolveAlias(context, original);
  if (node?.type !== 'ObjectExpression' || seen.has(node)) {
    for (const name of ['role', 'aria-live', 'live']) result.set(name, [unknown]);
    return;
  }
  seen.add(node);
  for (const prop of node.properties) {
    if (prop.type === 'SpreadElement') {
      setAttributes(context, result, prop.argument, seen);
      continue;
    }
    const key = prop.computed ? values(context, prop.key) : [prop.key.name ?? prop.key.value];
    if (key.length === 1 && key[0] !== unknown) result.set(key[0], values(context, prop.value));
    else for (const name of ['role', 'aria-live', 'live']) result.set(name, [unknown]);
  }
  seen.delete(node);
}

export default {
  meta: {
    type: 'problem',
    schema: [{ type: 'array', items: { type: ['string', 'null'] } }],
    messages: { owner: 'Use AsyncStatus for announcements in this surface.' },
  },
  create(context) {
    const entries = (context.options[0] ?? [null]).map((entry) => entry ?? undefined);
    return {
      JSXOpeningElement(node) {
        if (!applies(context, node, entries)) return;
        const alert = imported(context, node.name, 'Alert', 'ui/Alert');
        const native = /^[a-z]/.test(node.name.name ?? '');
        const attrs = new Map();
        for (const prop of node.attributes) {
          if (prop.type === 'JSXSpreadAttribute') {
            if (native || alert) setAttributes(context, attrs, prop.argument, new Set());
          } else if (!prop.value) attrs.set(prop.name.name, [true]);
          else attrs.set(prop.name.name, values(context, prop.value.expression ?? prop.value));
        }
        const role = attrs.get('role') ?? [];
        const live = attrs.get('aria-live') ?? [];
        if (
          role.some((value) => value === unknown || /(?:^|\s)(status|alert)(?:\s|$)/.test(value)) ||
          live.some((value) => value !== 'off' && value != null && value !== false) ||
          (alert && !(attrs.get('live') ?? [true]).every((value) => value === false))
        ) {
          context.report({ node, messageId: 'owner' });
        }
      },
    };
  },
};
