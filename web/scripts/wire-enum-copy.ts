import ts from 'typescript';

// These single-word tokens also need checking when control flow narrows an enum.
const plainTokens = new Set([
  'active',
  'autonomous',
  'creating',
  'deleted',
  'failed',
  'guarded',
  'high',
  'installing',
  'low',
  'medium',
  'minimal',
  'paused',
  'pausing',
  'preparing',
  'provisioning',
  'ready',
  'removed',
  'removing',
  'retired',
  'retiring',
  'reviving',
  'rotating',
  'starting',
  'stopped',
  'working',
]);
const compoundToken = /^[a-z]+(?:_[a-z0-9]+)+$/;

function isWireValue(node: ts.Expression, checker: ts.TypeChecker): boolean {
  const type = checker.getTypeAtLocation(node);
  const values = (type.isUnion() ? type.types : [type]).filter(
    (part) =>
      !(part.flags & (ts.TypeFlags.Undefined | ts.TypeFlags.Null | ts.TypeFlags.BooleanLiteral)),
  );
  if (
    values.length > 0 &&
    values.every(
      (part) =>
        part.isStringLiteral() && (plainTokens.has(part.value) || compoundToken.test(part.value)),
    )
  )
    return true;

  // Failure classes are versioned open strings at the public read boundary.
  const symbol = checker.getSymbolAtLocation(node);
  return (
    symbol?.getName() === 'class' &&
    symbol
      .getDeclarations()
      ?.some((declaration) =>
        declaration.getSourceFile().fileName.endsWith('/api-client/instances/types.ts'),
      ) === true
  );
}

export function wireEnumCopy(root: ts.Expression, checker: ts.TypeChecker): ts.Expression[] {
  if (ts.isParenthesizedExpression(root) || ts.isNonNullExpression(root)) {
    return wireEnumCopy(root.expression, checker);
  }
  if (ts.isConditionalExpression(root)) {
    return [...wireEnumCopy(root.whenTrue, checker), ...wireEnumCopy(root.whenFalse, checker)];
  }
  if (ts.isBinaryExpression(root)) {
    switch (root.operatorToken.kind) {
      case ts.SyntaxKind.AmpersandAmpersandToken:
        return wireEnumCopy(root.right, checker);
      case ts.SyntaxKind.BarBarToken:
      case ts.SyntaxKind.QuestionQuestionToken:
      case ts.SyntaxKind.PlusToken:
        return [...wireEnumCopy(root.left, checker), ...wireEnumCopy(root.right, checker)];
    }
  }
  if (ts.isTemplateExpression(root)) {
    return root.templateSpans.flatMap(({ expression }) => wireEnumCopy(expression, checker));
  }
  return isWireValue(root, checker) ? [root] : [];
}
