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

function directWrite(reference) {
  const { identifier, writeExpr } = reference;
  const parent = identifier.parent;
  // Destructuring writes record the source object, not the value assigned to each binding.
  if (
    (parent?.type === 'VariableDeclarator' && parent.id === identifier) ||
    (parent?.type === 'AssignmentExpression' &&
      parent.operator === '=' &&
      parent.left === identifier)
  )
    return writeExpr;
  return undefined;
}

function nativeHost(source, node, seen = new Set()) {
  if (node?.type === 'TSAsExpression' || node?.type === 'TSNonNullExpression')
    return nativeHost(source, node.expression, seen);
  if (node?.type !== 'Identifier') return false;
  const variable = findVariable(source.getScope(node), node);
  if (!variable?.defs.length) return hosts.has(node.name);
  if (seen.has(variable)) return false;
  seen.add(variable);
  const isAlias = variable.references.some(
    (reference) => reference.isWrite() && nativeHost(source, directWrite(reference), seen),
  );
  seen.delete(variable);
  return isAlias;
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
      if (pattern?.type !== 'ObjectPattern' || !nativeHost(source, input)) return;
      for (const property of pattern.properties) {
        if (
          property.type === 'Property' &&
          getPropertyName(property, source.getScope(property)) === 'fetch'
        )
          mark(property);
      }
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
