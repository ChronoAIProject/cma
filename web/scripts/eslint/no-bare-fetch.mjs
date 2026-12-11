import { createHash } from 'node:crypto';
import { existsSync, readFileSync } from 'node:fs';
import { relative } from 'node:path';
import { fileURLToPath } from 'node:url';
import { findVariable, getPropertyName } from '@eslint-community/eslint-utils';

const root = fileURLToPath(new URL('../../../', import.meta.url));
const baseline = JSON.parse(readFileSync(new URL('./bare-fetch-baseline.json', import.meta.url)));
const hosts = new Set(['window', 'globalThis', 'self']);
const ignored = new Set(['parent', 'loc', 'range', 'raw', 'start', 'end']);

for (const { file } of baseline) {
  if (!existsSync(new URL(`../../../${file}`, import.meta.url)))
    throw new Error(`Stale native fetch exception in ${file}`);
}

function fingerprint(node) {
  return createHash('sha256')
    .update(JSON.stringify(node, (key, value) => (ignored.has(key) ? undefined : value)))
    .digest('hex');
}

function enclosingSymbol(node) {
  const names = [];
  for (let current = node.parent; current; current = current.parent) {
    if (current.type === 'VariableDeclarator' && current.id.type === 'Identifier')
      names.push(current.id.name);
    if (current.type === 'FunctionDeclaration' && current.id) names.push(current.id.name);
    if (
      current.type === 'Property' &&
      current.key.type === 'Identifier' &&
      ['FunctionExpression', 'ArrowFunctionExpression'].includes(current.value.type)
    )
      names.push(current.key.name);
  }
  return names.reverse().join('.') || '<module>';
}

function globalReference(scope, name) {
  return (findVariable(scope, name)?.defs.length ?? 0) === 0;
}

function bindingWrite(source, reference) {
  const { identifier, writeExpr } = reference;
  const properties = [];
  let target = identifier;
  while (target.parent?.type === 'Property' && target.parent.value === target) {
    const property = target.parent;
    if (property.parent?.type !== 'ObjectPattern') return undefined;
    properties.unshift(getPropertyName(property, source.getScope(property)));
    target = property.parent;
  }
  const parent = target.parent;
  if (
    (parent?.type === 'VariableDeclarator' && parent.id === target) ||
    (parent?.type === 'AssignmentExpression' && parent.operator === '=' && parent.left === target)
  )
    return { node: parent, input: writeExpr, properties };
  return undefined;
}

function functionScope(source, node) {
  return source.getScope(node).variableScope;
}

function enclosingStatement(node) {
  let current = node;
  while (current.parent && !['BlockStatement', 'Program'].includes(current.parent.type))
    current = current.parent;
  return current;
}

function nativeHost(source, node, seen = new Set()) {
  if (!node) return false;
  if (
    [
      'TSAsExpression',
      'TSTypeAssertion',
      'TSNonNullExpression',
      'TSSatisfiesExpression',
      'ChainExpression',
    ].includes(node.type)
  )
    return nativeHost(source, node.expression, seen);
  if (node.type === 'MemberExpression') {
    return (
      hosts.has(getPropertyName(node, source.getScope(node))) &&
      nativeHost(source, node.object, seen)
    );
  }
  if (node.type !== 'Identifier') return false;
  const variable = findVariable(source.getScope(node), node);
  if (!variable?.defs.length) return hosts.has(node.name);
  if (seen.has(variable)) return false;

  const scope = functionScope(source, node);
  const block = enclosingStatement(node).parent;
  const writes = variable.references.filter((ref) => ref.isWrite()).reverse();
  seen.add(variable);
  try {
    for (const reference of writes) {
      const write = bindingWrite(source, reference);
      if (!write?.input) continue;
      const sameScope = functionScope(source, write.node) === scope;
      if (sameScope && write.node.range[1] > node.range[0]) continue;
      if (
        write.properties.every((name) => hosts.has(name)) &&
        nativeHost(source, write.input, seen)
      )
        return true;
      // A direct assignment in the same sequence replaces earlier writes.
      // A conditional or closure write may leave the earlier value reachable.
      const statement = enclosingStatement(write.node);
      if (
        sameScope &&
        statement.parent === block &&
        ((write.node.type === 'VariableDeclarator' && statement.type === 'VariableDeclaration') ||
          (statement.type === 'ExpressionStatement' && statement.expression === write.node))
      )
        return false;
    }
    return false;
  } finally {
    seen.delete(variable);
  }
}

function callOrReference(node) {
  const parent = node.parent;
  return parent?.type === 'CallExpression' && parent.callee === node ? parent : node;
}

function writesOnly(node) {
  return (
    node.parent?.type === 'AssignmentExpression' &&
    node.parent.left === node &&
    node.parent.operator === '='
  );
}

export default {
  meta: {
    type: 'problem',
    schema: [],
    messages: {
      nativeFetch:
        'Use the shared API client. Native fetch in {{symbol}} exceeds the baseline ({{found}} found, {{expected}} allowed).',
      stale:
        'Remove or update the stale native fetch exception for {{symbol}} ({{found}} found, {{expected}} expected).',
    },
  },
  create(context) {
    const source = context.sourceCode;
    const file = relative(root, context.physicalFilename).replaceAll('\\', '/');
    const exceptions = new Map(
      baseline
        .filter((entry) => entry.file === file)
        .map((entry) => [`${entry.symbol}:${entry.fingerprint}`, entry]),
    );
    const counts = new Map();
    const found = new Set();
    const mark = (node) => found.add(callOrReference(node));
    function destructuring(pattern, input) {
      if (!nativeHost(source, input)) return;
      function visit(target) {
        if (target?.type !== 'ObjectPattern') return;
        for (const property of target.properties) {
          if (property.type !== 'Property') continue;
          const name = getPropertyName(property, source.getScope(property));
          if (name === 'fetch') mark(property);
          else if (hosts.has(name)) visit(property.value);
        }
      }
      visit(pattern);
    }
    return {
      MemberExpression(node) {
        if (
          !writesOnly(node) &&
          nativeHost(source, node.object) &&
          getPropertyName(node, source.getScope(node)) === 'fetch'
        )
          mark(node);
      },
      VariableDeclarator(node) {
        destructuring(node.id, node.init);
      },
      AssignmentExpression(node) {
        destructuring(node.left, node.right);
      },
      'Program:exit'(node) {
        for (const scope of source.scopeManager.scopes) {
          for (const reference of scope.references) {
            const { identifier } = reference;
            if (
              identifier.name === 'fetch' &&
              identifier.parent?.type !== 'TSTypeQuery' &&
              reference.isRead() &&
              globalReference(scope, 'fetch')
            )
              mark(identifier);
          }
        }
        for (const access of found) {
          const symbol = enclosingSymbol(access);
          const hash = fingerprint(access);
          const id = `${symbol}:${hash}`;
          const count = (counts.get(id) ?? 0) + 1;
          counts.set(id, count);
          const expected = exceptions.get(id)?.count ?? 0;
          if (count > expected)
            context.report({
              node: access,
              messageId: 'nativeFetch',
              data: { symbol, found: count, expected },
            });
        }
        for (const [id, entry] of exceptions) {
          const count = counts.get(id) ?? 0;
          if (count < entry.count)
            context.report({
              node,
              messageId: 'stale',
              data: { symbol: entry.symbol, found: count, expected: entry.count },
            });
        }
      },
    };
  },
};
