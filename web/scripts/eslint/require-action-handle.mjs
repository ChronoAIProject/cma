import {
  binding,
  functionName,
  imported,
  isFunction,
  member,
  resolveAlias,
  unwrap,
} from './bindings.mjs';

const hook = (context, node) =>
  node?.type === 'CallExpression' &&
  imported(context, node.callee, 'useAsyncAction', 'ui/actions/useAsyncAction');

function literalCondition(context, expression) {
  const test = resolveAlias(context, expression);
  if (test?.type === 'Literal') return Boolean(test.value);
}

function rendered(context, node, component) {
  let returned = component.body.type !== 'BlockStatement';
  let child = node;
  for (const parent of context.sourceCode.getAncestors(node).reverse()) {
    if (parent === component) return returned;
    if (isFunction(parent)) return false;
    if (parent.type === 'IfStatement' || parent.type === 'ConditionalExpression') {
      const truth = literalCondition(context, parent.test);
      if (
        (truth === false && child === parent.consequent) ||
        (truth === true && child === parent.alternate)
      )
        return false;
    }
    if (
      parent.type === 'LogicalExpression' &&
      child === parent.right &&
      ((parent.operator === '&&' && literalCondition(context, parent.left) === false) ||
        (parent.operator === '||' && literalCondition(context, parent.left) === true))
    )
      return false;
    if (parent.type === 'ReturnStatement') returned = true;
    if (parent.type === 'VariableDeclarator') {
      // A JSX initializer contributes only when its binding is returned.
      const variable = context.sourceCode.getDeclaredVariables(parent)[0];
      returned = variable?.references.some(
        ({ identifier }) =>
          identifier.parent?.type === 'ReturnStatement' && rendered(context, identifier, component),
      );
    }
    if (parent.type === 'ExpressionStatement' || parent.type === 'SequenceExpression') return false;
    child = parent;
  }
  return false;
}

function handleType(context, expression) {
  const { program, esTreeNodeToTSNodeMap } = context.sourceCode.parserServices ?? {};
  if (!program) return;
  const type = program.getTypeChecker().getTypeAtLocation(esTreeNodeToTSNodeMap.get(expression));
  return type
    .getSymbol()
    ?.declarations?.some(
      (node) =>
        node.name?.getText() === 'AsyncActionHandle' &&
        /\/ui\/actions\/types\.ts$/.test(node.getSourceFile().fileName.replaceAll('\\', '/')),
    );
}

function isHandle(context, expression) {
  return (
    hook(context, resolveAlias(context, expression)) ||
    (['Identifier', 'MemberExpression'].includes(unwrap(expression)?.type) &&
      handleType(context, expression))
  );
}

function visit(context, node, predicate, seen = new Set()) {
  node = resolveAlias(context, node);
  if (!node?.type || seen.has(node)) return false;
  seen.add(node);
  if (predicate(node)) return true;
  if (node.type === 'Identifier') {
    const def = binding(context, node)?.defs[0];
    if (def?.type === 'FunctionName' && visit(context, def.node, predicate, seen)) return true;
  }
  return (context.sourceCode.visitorKeys[node.type] ?? []).some((key) =>
    Array.isArray(node[key])
      ? node[key].some((child) => visit(context, child, predicate, seen))
      : visit(context, node[key], predicate, seen),
  );
}

function adapterTargets(context, options) {
  const object = resolveAlias(context, options);
  if (object?.type !== 'ObjectExpression') return [];
  const targets = [];
  for (const prop of object.properties) {
    if (
      prop.type !== 'Property' ||
      !['execute', 'reconcile'].includes(prop.key.name ?? prop.key.value)
    )
      continue;
    const adapter = resolveAlias(context, prop.value);
    if (adapter?.type === 'Identifier') {
      const target = binding(context, adapter);
      if (target) targets.push(target);
    } else if (/FunctionExpression$/.test(adapter?.type)) {
      visit(context, adapter.body, (node) => {
        if (node.type === 'CallExpression' && node.callee.type === 'Identifier') {
          const target = binding(context, node.callee);
          if (target) targets.push(target);
        }
        return false;
      });
    }
  }
  return targets;
}

const events = /^(?:onClick|onSubmit|onKeyDown|onKeyUp)$/;
const dispatchMethods = ['run', 'reconcile'];

function sameHandle(context, left, right) {
  if (left === right) return true;
  const variable = binding(context, left);
  if (variable && variable === binding(context, right)) return true;
  const property = member(left);
  return Boolean(
    property &&
    property === member(right) &&
    sameHandle(context, resolveAlias(context, left.object), resolveAlias(context, right.object)),
  );
}

export default {
  meta: {
    type: 'problem',
    schema: [{ type: 'array', items: { type: 'string' } }],
    messages: {
      missing: 'Render an imported ActionButton with the shared action handle in {{entry}}.',
      handle: 'Pass the shared action handle to ActionButton.',
      bypass: 'Dispatch the registered operation through its shared action handle.',
    },
  },
  create(context) {
    const names = new Set(context.options[0] ?? []);
    const components = new Map();
    const find = (node) =>
      context.sourceCode.getAncestors(node).findLast((item) => components.has(item));

    function enter(node) {
      const name = functionName(node);
      if (names.has(name))
        components.set(node, { name, handles: new Set(), adapters: new Set(), controls: [] });
    }

    function control(state, node) {
      const custom = imported(context, node.name, 'ActionButton', 'ui/actions/ActionButton');
      const attrs = node.attributes.filter((attr) => attr.type === 'JSXAttribute');
      if (custom) {
        const action = attrs.find((attr) => attr.name.name === 'action');
        const expression = action?.value?.expression;
        if (
          !expression ||
          !isHandle(context, expression) ||
          node.attributes
            .slice(node.attributes.indexOf(action) + 1)
            .some((attr) => attr.type === 'JSXSpreadAttribute' || attr.name.name === 'action')
        ) {
          context.report({ node, messageId: 'handle' });
        } else state.handles.add(resolveAlias(context, expression));
      }
      for (const attr of attrs) {
        const name = attr.name.name;
        if (events.test(name)) state.controls.push({ attr, nativeClick: name === 'onClick' });
      }
    }

    return {
      FunctionDeclaration: enter,
      ArrowFunctionExpression: enter,
      FunctionExpression: enter,
      CallExpression(node) {
        const state = components.get(find(node));
        if (state && hook(context, node)) {
          for (const target of adapterTargets(context, node.arguments[0]))
            state.adapters.add(target);
        }
      },
      JSXOpeningElement(node) {
        const component = find(node);
        if (component && rendered(context, node, component))
          control(components.get(component), node);
      },
      'Program:exit'(node) {
        const seen = new Set();
        for (const [component, state] of components) {
          seen.add(state.name);
          if (state.handles.size === 0)
            context.report({ node: component, messageId: 'missing', data: { entry: state.name } });
          for (const { attr, nativeClick } of state.controls) {
            const expression = attr.value?.expression;
            function bypassesHandle(original) {
              const callee = resolveAlias(context, original);
              if (state.adapters.has(binding(context, callee))) return true;
              if (!dispatchMethods.includes(member(callee)) || !isHandle(context, callee.object))
                return false;
              const handle = resolveAlias(context, callee.object);
              return (
                nativeClick ||
                ![...state.handles].some((shared) => sameHandle(context, shared, handle))
              );
            }
            const bypass =
              bypassesHandle(expression) ||
              visit(
                context,
                expression,
                (value) =>
                  (nativeClick && (value.async || value.type === 'AwaitExpression')) ||
                  (value.type === 'CallExpression' && bypassesHandle(value.callee)),
              );
            if (bypass) context.report({ node: attr, messageId: 'bypass' });
          }
        }
        for (const name of names)
          if (!seen.has(name))
            context.report({ node, messageId: 'missing', data: { entry: name } });
      },
    };
  },
};
