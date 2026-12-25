/**
 * The Tailwind rules read class names in attributes, in constants whose name ends in `Class` or
 * `Classes`, and in the listed argument of a builder. This rule closes the gap: a class name or a
 * style that comes from anywhere else would reach the page without being checked.
 */
const classAttribute = /[cC]lass(?:es|Name)?$/;
const placementAttribute = /^placement$|Placement$/;
const classConstant = /[cC]lass(?:es)?$/;
const placementConstant = /[pP]lacementClass(?:es)?$/;
/** Names for what a caller hands in. Lint has read it there. */
export const handedIn = /^(?:className|placement)$|(?:ClassName|Placement)$/;
const builder = /ClassName$/;
/** A sheet of ours. Those in `src/styles` and those of a library style what has no class of ours. */
const stylesheet = /^\.(?!.*\/styles\/[^/]*$).*\.css(?:\?.*)?$/;

const wrappers = new Set([
  'JSXExpressionContainer',
  'ChainExpression',
  'TSAsExpression',
  'TSNonNullExpression',
  'TSSatisfiesExpression',
]);
export function unwrap(original) {
  let node = original;
  while (node && wrappers.has(node.type)) node = node.expression;
  return node;
}
/** The array behind `[a, b].filter(Boolean).join(' ')`. */
export function joined({ callee }) {
  return callee.type === 'MemberExpression' && /^(?:filter|join)$/.test(callee.property.name)
    ? callee.object
    : undefined;
}
/** The place where this file declares a name. */
export function definition(context, node) {
  let scope = context.sourceCode.getScope(node);
  while (scope && !scope.set.has(node.name)) scope = scope.upper;
  return scope?.set.get(node.name).defs[0];
}
const isFunction = (node) => /^(?:Arrow)?Function/.test(unwrap(node)?.type ?? '');
const nameOf = (node) =>
  node?.type === 'MemberExpression' && !node.computed ? node.property.name : node?.name;

export default {
  meta: {
    type: 'problem',
    schema: [
      {
        type: 'object',
        properties: {
          /** The argument that holds a placement, for each builder that converted files call. */
          builders: { type: 'object', additionalProperties: { type: 'integer' } },
          /** The values of React Aria's own `placement`. */
          sides: { type: 'array', items: { type: 'string' } },
        },
        required: ['builders', 'sides'],
        additionalProperties: false,
      },
    ],
    messages: {
      source:
        'Write class names in the attribute or in a constant whose name ends in "Class" or "Classes". Lint reads only those.',
      placement:
        'Write placement classes in the attribute or in a constant whose name ends in "PlacementClass".',
      builder:
        'List this builder in scripts/eslint/tailwind.mjs. Lint reads its placement only then.',
      stylesheet: 'A converted file takes its style from utilities, not from a sheet.',
      shared: 'Class names stay in their file. Share a component or a listed builder.',
      renamed: 'Lint has not read this value as a class name. Keep its own name.',
      style:
        'Only a value measured at run time may be an inline style. Use utilities for the rest.',
      spread:
        'This spread could carry a class that lint has not read. Set className or placement after it, or take className out of the rest.',
    },
  },
  create(context) {
    const { builders, sides } = context.options[0];
    const sideWords = new Set(sides.flatMap((side) => side.split(' ')));
    const classes = { constant: classConstant, messageId: 'source' };
    const placements = { constant: placementConstant, messageId: 'placement' };
    /** The rules for a value under this name, or undefined where the name holds no class. */
    function kindOf(name = '') {
      if (placementAttribute.test(name) || placementConstant.test(name)) return placements;
      return classAttribute.test(name) ? classes : undefined;
    }

    /** Is this a listed builder, or a function of this file whose name says that it is one? */
    function isBuilder(callee) {
      if (callee.type !== 'Identifier' || !builder.test(callee.name)) return false;
      if (Object.hasOwn(builders, callee.name)) return true;
      const { type, node } = definition(context, callee) ?? {};
      return type === 'FunctionName' || (type === 'Variable' && isFunction(node.init));
    }

    /** `readable` is true where the Tailwind rules read a plain string. */
    function check(original, { constant, messageId, readable }) {
      const next = (part, options) => check(part, { constant, messageId, readable, ...options });
      const node = unwrap(original);
      const report = () => context.report({ node, messageId });
      switch (node?.type) {
        case undefined:
          return;
        case 'Literal': {
          if (typeof node.value !== 'string') return;
          const isPlacement = messageId === 'placement';
          if (isPlacement && sides.includes(node.value)) return;
          const mixed = isPlacement && node.value.split(/\s+/).some((word) => sideWords.has(word));
          if (mixed || !readable) report();
          return;
        }
        case 'TemplateLiteral':
          if (!readable && node.quasis.some(({ value }) => value.raw.trim())) report();
          node.expressions.forEach((part) => next(part));
          return;
        case 'Identifier':
          if (node.name !== 'undefined' && !constant.test(node.name) && !handedIn.test(node.name))
            report();
          return;
        case 'MemberExpression':
          next(node.object, { readable: false });
          return;
        case 'ConditionalExpression':
          next(node.consequent);
          next(node.alternate);
          return;
        case 'LogicalExpression':
          if (node.operator !== '&&') next(node.left);
          next(node.right);
          return;
        case 'ArrayExpression':
          node.elements.forEach((part) => next(part, { readable: false }));
          return;
        case 'CallExpression': {
          const parts = joined(node);
          if (parts) next(parts, { readable: false });
          else if (!isBuilder(node.callee)) report();
          return;
        }
        default:
          report();
      }
    }

    /** Entries of a class constant. The Tailwind rules read those. */
    const read = new WeakSet();
    function checkConstant(original, kind) {
      const node = unwrap(original);
      if (node?.type !== 'ObjectExpression') {
        check(node, { ...kind, readable: true });
        return;
      }
      node.properties.forEach((property) => {
        read.add(property);
        checkConstant(property.value ?? property.argument, kind);
      });
    }

    /** Is a part of this style known while the code is written? Then it is a utility. */
    function isFixed(original) {
      const node = unwrap(original);
      switch (node?.type) {
        case 'Literal':
          return true;
        case 'TemplateLiteral':
          return node.expressions.length === 0;
        case 'UnaryExpression':
          return isFixed(node.argument);
        case 'ConditionalExpression':
          return isFixed(node.consequent) || isFixed(node.alternate);
        case 'LogicalExpression':
          return node.operator === '&&' && isFixed(node.right);
        case 'ObjectExpression':
          return node.properties.some(({ value }) => value && isFixed(value));
        case 'Identifier': {
          const init = unwrap(definition(context, node)?.node.init);
          return init?.type === 'ObjectExpression' && isFixed(init);
        }
        default:
          return false;
      }
    }

    function checkSource(node) {
      if (typeof node.source?.value === 'string' && stylesheet.test(node.source.value))
        context.report({ node, messageId: 'stylesheet' });
    }

    /** Does the destructuring that made this rest take `className` out of it? */
    function withoutClass(node) {
      if (node.type !== 'Identifier') return false;
      const rest = definition(context, node)?.name.parent;
      return (
        rest?.type === 'RestElement' &&
        rest.parent.type === 'ObjectPattern' &&
        rest.parent.properties.some(({ key }) => key?.name === 'className')
      );
    }

    const functions = [];
    function enter(node) {
      functions.push(builder.test((node.id ?? node.parent?.id)?.name ?? ''));
    }
    return {
      ImportDeclaration(node) {
        checkSource(node);
        node.specifiers.forEach((specifier) => {
          const { name } = specifier.local;
          if (node.importKind !== 'type' && kindOf(name) && !Object.hasOwn(builders, name))
            context.report({ node: specifier, messageId: 'shared' });
        });
      },
      ImportExpression: checkSource,
      ExportAllDeclaration: checkSource,
      ExportNamedDeclaration: checkSource,
      JSXAttribute(node) {
        const name = node.name.name.name ?? node.name.name;
        if (name === 'style') {
          if (isFixed(node.value)) context.report({ node, messageId: 'style' });
          return;
        }
        const kind = kindOf(name);
        if (kind) check(node.value, { ...kind, readable: true });
      },
      JSXSpreadAttribute(node) {
        const { attributes } = node.parent;
        const replaced = attributes
          .slice(attributes.indexOf(node) + 1)
          .some(({ name }) => name?.name === 'className' || name?.name === 'placement');
        if (!replaced && !withoutClass(unwrap(node.argument)))
          context.report({ node, messageId: 'spread' });
      },
      VariableDeclarator({ id, init }) {
        if (id.type === 'ArrayPattern') {
          id.elements.forEach((part) => {
            const kind = kindOf(nameOf(part));
            if (kind) context.report({ node: part, messageId: kind.messageId });
          });
          return;
        }
        const kind = id.type === 'Identifier' ? kindOf(id.name) : undefined;
        if (!kind || !init) return;
        if (classConstant.test(id.name)) checkConstant(init, kind);
        else if (!isFunction(init)) check(init, { ...kind, readable: false });
      },
      AssignmentPattern({ left, right }) {
        const kind = kindOf(nameOf(left));
        if (kind) check(right, { ...kind, readable: false });
      },
      AssignmentExpression({ left, right }) {
        const kind = kindOf(nameOf(left));
        if (kind) check(right, { ...kind, readable: false });
      },
      Property(node) {
        const kind = kindOf(node.key.name ?? node.key.value);
        if (node.parent.type === 'ObjectPattern') {
          const { left = node.value } = node.value;
          if (!kind && kindOf(nameOf(left))) context.report({ node, messageId: 'renamed' });
        } else if (kind && !read.has(node)) {
          check(node.value, { ...kind, readable: false });
        }
      },
      CallExpression({ callee, arguments: parts }) {
        if (callee.type !== 'Identifier' || !builder.test(callee.name)) return;
        if (Object.hasOwn(builders, callee.name)) {
          check(parts[builders[callee.name]], { ...placements, readable: true });
          return;
        }
        parts.forEach((part) => {
          const { type, value } = unwrap(part);
          if (type === 'TemplateLiteral' || typeof value === 'string')
            context.report({ node: part, messageId: 'builder' });
        });
      },
      FunctionDeclaration: enter,
      'FunctionDeclaration:exit': () => functions.pop(),
      FunctionExpression: enter,
      'FunctionExpression:exit': () => functions.pop(),
      ArrowFunctionExpression(node) {
        enter(node);
        if (functions.at(-1) && node.body.type !== 'BlockStatement')
          check(node.body, { ...classes, readable: false });
      },
      'ArrowFunctionExpression:exit': () => functions.pop(),
      ReturnStatement({ argument }) {
        if (functions.at(-1)) check(argument, { ...classes, readable: false });
      },
    };
  },
};
