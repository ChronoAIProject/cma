import {
  binding,
  functionName,
  imported,
  initializer,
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
  let returned = false;
  let child = node;
  for (const parent of context.sourceCode.getAncestors(node).reverse()) {
    if (isFunction(parent)) {
      const contributes =
        returned || (child === parent.body && parent.body.type !== 'BlockStatement');
      if (parent === component) return contributes;
      if (!contributes || !isCollectionCallback(parent)) return false;
      // The returned element becomes part of the map result. Follow that result to the component.
      returned = false;
    }
    if (parent.type === 'CallExpression' && !isCollectionCallback(child)) return false;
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

function isCollectionCallback(node) {
  const call = node.parent;
  return (
    isFunction(node) &&
    call?.type === 'CallExpression' &&
    call.arguments[0] === node &&
    ['map', 'flatMap'].includes(member(call.callee))
  );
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

function visit(context, node, predicate) {
  if (!node?.type) return false;
  if (predicate(node)) return true;
  return (context.sourceCode.visitorKeys[node.type] ?? []).some((key) =>
    Array.isArray(node[key])
      ? node[key].some((child) => visit(context, child, predicate))
      : visit(context, node[key], predicate),
  );
}

function dispatches(context, expression, bypassesHandle, seen = new Set()) {
  const callback = resolveAlias(context, expression);
  if (bypassesHandle(expression)) return true;
  if (!callback || seen.has(callback)) return false;
  seen.add(callback);
  if (callback.type === 'ConditionalExpression')
    return [callback.consequent, callback.alternate].some((branch) =>
      dispatches(context, branch, bypassesHandle, seen),
    );

  // Follow functions the handler calls. Reading a handle does not execute its initializer.
  const def = binding(context, callback)?.defs[0];
  const handler = def?.type === 'FunctionName' ? def.node : callback;
  return (
    isFunction(handler) &&
    visit(
      context,
      handler.body,
      (node) =>
        node.type === 'CallExpression' && dispatches(context, node.callee, bypassesHandle, seen),
    )
  );
}

function callbackBindings(context, expression) {
  const variables = new Set();
  let variable = binding(context, unwrap(expression));
  while (variable && !variables.has(variable)) {
    variables.add(variable);
    variable = binding(context, unwrap(initializer(variable)));
  }
  return variables;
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
    targets.push(...callbackBindings(context, prop.value));
    const adapter = resolveAlias(context, prop.value);
    if (isFunction(adapter)) {
      visit(context, adapter.body, (node) => {
        if (node.type === 'CallExpression') targets.push(...callbackBindings(context, node.callee));
        return false;
      });
    }
  }
  return targets;
}

const events = /^(?:onClick|onSubmit|onKeyDown|onKeyUp)$/;
const dispatchMethods = ['run', 'reconcile'];

function effectiveAttributes(context, attributes) {
  const effective = new Map();
  const seen = new Set();

  function set(name, expression, node) {
    if (name === 'action' || events.test(name)) effective.set(name, { expression, node });
  }

  function spread(expression) {
    const object = resolveAlias(context, expression);
    if (object?.type !== 'ObjectExpression' || seen.has(object)) {
      // An unknown spread can replace the handle, but cannot prove a known bypass was removed.
      effective.delete('action');
      return;
    }
    seen.add(object);
    for (const prop of object.properties) {
      if (prop.type === 'SpreadElement') {
        spread(prop.argument);
        continue;
      }
      const key = prop.computed ? resolveAlias(context, prop.key) : prop.key;
      if (key.type === 'Literal') set(key.value, prop.value, prop);
      else if (!prop.computed) set(key.name, prop.value, prop);
      else effective.delete('action');
    }
    seen.delete(object);
  }

  for (const attr of attributes) {
    if (attr.type === 'JSXSpreadAttribute') spread(attr.argument);
    else set(attr.name.name, attr.value?.expression, attr);
  }
  return effective;
}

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
      const attrs = effectiveAttributes(context, node.attributes);
      if (custom) {
        const expression = attrs.get('action')?.expression;
        if (!expression || !isHandle(context, expression)) {
          context.report({ node, messageId: 'handle' });
        } else state.handles.add(resolveAlias(context, expression));
      }
      for (const [name, attr] of attrs) {
        if (events.test(name)) state.controls.push({ ...attr, nativeClick: name === 'onClick' });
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
          for (const { node, expression, nativeClick } of state.controls) {
            function bypassesHandle(original) {
              const callee = resolveAlias(context, original);
              for (const variable of callbackBindings(context, original))
                if (state.adapters.has(variable)) return true;
              if (!dispatchMethods.includes(member(callee)) || !isHandle(context, callee.object))
                return false;
              const handle = resolveAlias(context, callee.object);
              return (
                nativeClick ||
                ![...state.handles].some((shared) => sameHandle(context, shared, handle))
              );
            }
            if (dispatches(context, expression, bypassesHandle))
              context.report({ node, messageId: 'bypass' });
          }
        }
        for (const name of names)
          if (!seen.has(name))
            context.report({ node, messageId: 'missing', data: { entry: name } });
      },
    };
  },
};
