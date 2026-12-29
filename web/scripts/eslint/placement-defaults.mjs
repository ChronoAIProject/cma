import { definition, handedIn, joined, unwrap } from './class-name-source.mjs';

/**
 * Two utilities for one property have the same strength, and the order in the sheet decides, not
 * the order in the attribute. A component that joins its own classes with a caller's placement
 * therefore writes its own value of such a property with `base:`, which always loses.
 */
export default {
  meta: {
    type: 'problem',
    schema: [
      {
        type: 'object',
        properties: { restrict: { type: 'string' } },
        required: ['restrict'],
        additionalProperties: false,
      },
    ],
    messages: {
      base: 'A placement could not change "{{word}}" reliably. Write it with base: before the utility, and size-8 as h-8 base:w-8. Let the parent set a distance, with gap.',
    },
  },
  create(context) {
    const restricted = new RegExp(context.options[0].restrict);

    /** Every string an expression can stand for, as far as this file tells. */
    function strings(original, keys = []) {
      const node = unwrap(original);
      switch (node?.type) {
        case 'Literal':
          return [{ node, text: String(node.value) }];
        case 'TemplateLiteral':
          return [
            ...node.quasis.map((part) => ({ node: part, text: part.value.raw })),
            ...node.expressions.flatMap((part) => strings(part)),
          ];
        case 'Identifier':
          return strings(definition(context, node)?.node.init, keys);
        case 'MemberExpression':
          return strings(node.object, [node.computed ? undefined : node.property.name, ...keys]);
        case 'ObjectExpression': {
          const [key, ...rest] = keys;
          return node.properties
            .filter((entry) => key === undefined || (entry.key?.name ?? entry.key?.value) === key)
            .flatMap((entry) => strings(entry.value, rest));
        }
        case 'ConditionalExpression':
          return [...strings(node.consequent, keys), ...strings(node.alternate, keys)];
        case 'LogicalExpression':
          return [...strings(node.left, keys), ...strings(node.right, keys)];
        case 'ArrayExpression':
          return node.elements.flatMap((part) => strings(part));
        case 'CallExpression':
          return strings(joined(node));
        default:
          return [];
      }
    }

    /** Does this part come from the caller, also through a constant? */
    function isHandedIn(original) {
      const node = unwrap(original);
      switch (node?.type) {
        case 'Identifier':
          return handedIn.test(node.name) || isHandedIn(definition(context, node)?.node.init);
        case 'ArrayExpression':
          return node.elements.some(isHandedIn);
        case 'CallExpression':
          return isHandedIn(joined(node));
        case 'LogicalExpression':
          return isHandedIn(node.left) || isHandedIn(node.right);
        case 'ConditionalExpression':
          return isHandedIn(node.consequent) || isHandedIn(node.alternate);
        case 'TemplateLiteral':
          return node.expressions.some(isHandedIn);
        default:
          return false;
      }
    }

    const reported = new Set();
    function check(node, parts) {
      if (!parts.some(isHandedIn)) return;
      strings(node).forEach(({ node: string, text }) =>
        text.split(/\s+/).forEach((word) => {
          const key = `${string.range[0]} ${word}`;
          if (!restricted.test(word) || reported.has(key)) return;
          reported.add(key);
          context.report({ node: string, messageId: 'base', data: { word } });
        }),
      );
    }
    return {
      ArrayExpression: (node) => check(node, node.elements),
      TemplateLiteral: (node) => check(node, node.expressions),
    };
  },
};
