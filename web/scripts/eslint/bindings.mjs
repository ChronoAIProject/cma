// Resolve the nearest binding so a local alias or shadow cannot impersonate an import.
export function binding(context, node) {
  if (node?.type !== 'Identifier' && node?.type !== 'JSXIdentifier') return;
  for (let scope = context.sourceCode.getScope(node); scope; scope = scope.upper) {
    const found = scope.set.get(node.name);
    if (found) return found;
  }
}

export function unwrap(node) {
  while (
    node &&
    ['ChainExpression', 'TSAsExpression', 'TSNonNullExpression', 'TSSatisfiesExpression'].includes(
      node.type,
    )
  ) {
    node = node.expression;
  }
  return node;
}

export function initializer(variable) {
  const def = variable?.defs[0];
  return variable?.defs.length === 1 &&
    def?.type === 'Variable' &&
    def.parent.kind === 'const' &&
    def.node.id.type === 'Identifier'
    ? def.node.init
    : undefined;
}

export function imported(context, node, name, module) {
  const def = binding(context, node)?.defs[0];
  return (
    def?.type === 'ImportBinding' &&
    def.node.type === 'ImportSpecifier' &&
    def.node.imported.name === name &&
    (def.parent.source.value === module || def.parent.source.value.endsWith('/' + module))
  );
}

export function resolveAlias(context, node, seen = new Set()) {
  node = unwrap(node);
  const variable = binding(context, node);
  const init = initializer(variable);
  if (!init || seen.has(variable)) return node;
  seen.add(variable);
  return resolveAlias(context, init, seen);
}

export function member(node) {
  return node?.type === 'MemberExpression'
    ? node.computed
      ? node.property.type === 'Literal' && node.property.value
      : node.property.name
    : undefined;
}

export function isFunction(node) {
  return ['FunctionDeclaration', 'FunctionExpression', 'ArrowFunctionExpression'].includes(
    node?.type,
  );
}

export function functionName(node) {
  return isFunction(node)
    ? (node.id?.name ??
        (node.parent?.type === 'VariableDeclarator' ? node.parent.id.name : undefined))
    : undefined;
}

export function applies(context, node, entries) {
  return entries.some(
    (entry) =>
      entry === undefined ||
      context.sourceCode.getAncestors(node).some((ancestor) => functionName(ancestor) === entry),
  );
}

export function domType(context, node, names) {
  const { program, esTreeNodeToTSNodeMap } = context.sourceCode.parserServices ?? {};
  if (!program) return false;
  const type = program.getTypeChecker().getTypeAtLocation(esTreeNodeToTSNodeMap.get(node));
  const parts = type.isUnionOrIntersection() ? type.types : [type];
  return parts.some((part) =>
    part.getSymbol()?.declarations?.some((declaration) => {
      const filename = declaration.getSourceFile().fileName.replaceAll('\\', '/');
      return filename.endsWith('/typescript/lib/lib.dom.d.ts') && names.test(part.getSymbol().name);
    }),
  );
}
