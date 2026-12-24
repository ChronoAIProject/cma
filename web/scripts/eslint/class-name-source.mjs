/**
 * The Tailwind rules read class names in attributes and in constants whose name ends in
 * `Class` or `Classes`. This rule closes the gap: a class name that comes from anywhere
 * else would reach the page without being checked.
 */
const classAttribute = /^className$|ClassName$/;
const placementAttribute = /^placement$|Placement$/;
const classConstant = /[cC]lass(?:es)?$/;
const placementConstant = /[pP]lacementClass(?:es)?$/;
const forwarded = /^(?:className|placement)$/;
const builder = /ClassName$/;

const wrappers = new Set([
  'JSXExpressionContainer',
  'ChainExpression',
  'TSAsExpression',
  'TSNonNullExpression',
  'TSSatisfiesExpression',
]);

export default {
  meta: {
    type: 'problem',
    schema: [],
    messages: {
      source:
        'Write class names in the attribute or in a constant whose name ends in "Class" or "Classes". Lint reads only those.',
      placement:
        'Write placement classes in the attribute or in a constant whose name ends in "PlacementClass".',
    },
  },
  create(context) {
    /** `readable` is true where the Tailwind rules read a plain string. */
    function check(original, { constant, messageId, readable }) {
      const next = (node, options) => check(node, { constant, messageId, readable, ...options });
      let node = original;
      while (node && wrappers.has(node.type)) node = node.expression;
      const report = () => context.report({ node, messageId });
      switch (node?.type) {
        case undefined:
          return;
        case 'Literal':
          if (typeof node.value === 'string' && !readable) report();
          return;
        case 'TemplateLiteral':
          if (!readable && node.quasis.some(({ value }) => value.raw.trim())) report();
          node.expressions.forEach((part) => next(part));
          return;
        case 'Identifier':
          if (node.name !== 'undefined' && !constant.test(node.name) && !forwarded.test(node.name))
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
          const { callee } = node;
          // [a, b].filter(Boolean).join(' ')
          if (callee.type === 'MemberExpression' && /^(?:filter|join)$/.test(callee.property.name))
            next(callee.object, { readable: false });
          else if (callee.type !== 'Identifier' || !builder.test(callee.name)) report();
          return;
        }
        default:
          report();
      }
    }
    const classes = { constant: classConstant, messageId: 'source' };
    const functions = [];
    function enter(node) {
      functions.push(builder.test((node.id ?? node.parent?.id)?.name ?? ''));
    }
    return {
      JSXAttribute({ name, value }) {
        const text = name.name.name ?? name.name;
        if (placementAttribute.test(text))
          check(value, { constant: placementConstant, messageId: 'placement', readable: true });
        else if (classAttribute.test(text)) check(value, { ...classes, readable: true });
      },
      VariableDeclarator({ id, init }) {
        if (id.type !== 'Identifier' || !classConstant.test(id.name)) return;
        const values = (node) => {
          let value = node;
          while (value && wrappers.has(value.type)) value = value.expression;
          if (value?.type === 'ObjectExpression')
            value.properties.forEach((property) => values(property.value ?? property.argument));
          else check(value, { ...classes, readable: true });
        };
        values(init);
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
