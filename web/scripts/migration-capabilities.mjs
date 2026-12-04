import { relative, resolve } from 'node:path';
import ts from 'typescript';

// These adapters apply a primitive while their caller supplies the lifetime or target.
const helpers = new Map([
  ['api-client/cancellation.ts:createRequestCancellation', 'abortController'],
  ['ui/focus.ts:focusTarget', 'focus'],
  ['ui/focus/focusElement.ts:focusElement', 'focus'],
  ['ui/focus/focusElement.ts:focusPopup', 'focus'],
  ['ui/focusWhenUnclaimed.ts:focusWhenUnclaimed', 'focus'],
]);

const browserGlobals = new Set(['window', 'globalThis', 'self']);

function memberName(node) {
  if (ts.isPropertyAccessExpression(node)) return node.name.text;
  if (
    ts.isElementAccessExpression(node) &&
    node.argumentExpression &&
    ts.isStringLiteralLike(node.argumentExpression)
  )
    return node.argumentExpression.text;
}

function unwrap(node) {
  while (
    ts.isParenthesizedExpression(node) ||
    ts.isAsExpression(node) ||
    ts.isSatisfiesExpression(node) ||
    ts.isNonNullExpression(node) ||
    ts.isTypeAssertionExpression(node)
  )
    node = node.expression;
  return node;
}

function constBinding(node) {
  return ts.isVariableDeclaration(node) && (node.parent.flags & ts.NodeFlags.Const) !== 0;
}

function soleOperation(fn) {
  if (!fn.body) return;
  if (!ts.isBlock(fn.body)) return unwrap(fn.body);
  function operation(statement) {
    if (ts.isBlock(statement) && statement.statements.length === 1)
      return operation(statement.statements[0]);
    if (ts.isIfStatement(statement) && !statement.elseStatement)
      return operation(statement.thenStatement);
    if (
      (ts.isReturnStatement(statement) || ts.isExpressionStatement(statement)) &&
      statement.expression
    )
      return unwrap(statement.expression);
  }
  return operation(fn.body);
}

export function sourcePath(root, source) {
  return relative(root, source.fileName).replaceAll('\\', '/');
}

export function capabilityAnchor(node) {
  const scanner = ts.createScanner(
    ts.ScriptTarget.Latest,
    true,
    ts.LanguageVariant.Standard,
    node.getText(),
  );
  const tokens = [];
  while (scanner.scan() !== ts.SyntaxKind.EndOfFileToken) tokens.push(scanner.getTokenText());
  return tokens.join(' ');
}

function isRefCallback(expression, parent) {
  if (ts.isConditionalExpression(parent) && parent.condition !== expression) parent = parent.parent;
  return (
    ts.isJsxExpression(parent) &&
    ts.isJsxAttribute(parent.parent) &&
    parent.parent.name.getText() === 'ref'
  );
}

export function capabilityResolver(program, root) {
  const checker = program.getTypeChecker();
  const resolutions = new Map();

  function unalias(symbol) {
    return symbol?.flags & ts.SymbolFlags.Alias ? checker.getAliasedSymbol(symbol) : symbol;
  }

  function namespace(node) {
    const symbol = unalias(checker.getSymbolAtLocation(unwrap(node)));
    return symbol?.flags & ts.SymbolFlags.Module ? symbol : undefined;
  }

  function exportedMetrics(module) {
    return new Set(
      module &&
        checker
          .getExportsOfModule(module)
          .map((symbol) => resolveSymbol(symbol)?.metric)
          .filter(Boolean),
    );
  }

  function namedSymbol(expression) {
    if (ts.isIdentifier(expression)) return checker.getSymbolAtLocation(expression);
    if (ts.isPropertyAccessExpression(expression))
      return checker.getSymbolAtLocation(expression.name);
    if (ts.isElementAccessExpression(expression)) {
      const name = memberName(expression);
      if (name === undefined) return;
      const module = namespace(expression.expression);
      if (module) return checker.getExportsOfModule(module).find((symbol) => symbol.name === name);
      return checker.getSymbolAtLocation(expression.argumentExpression);
    }
  }

  function isGlobal(node) {
    if (!ts.isIdentifier(node)) return false;
    const symbol = checker.getSymbolAtLocation(node);
    return (
      !symbol ||
      symbol.declarations?.some((item) => program.isSourceFileDefaultLibrary(item.getSourceFile()))
    );
  }

  function native(node) {
    if (ts.isCallExpression(node) && memberName(unwrap(node.expression)) === 'focus')
      return 'focus';
    if (!ts.isNewExpression(node)) return;
    const callee = unwrap(node.expression);
    if (ts.isIdentifier(callee) && callee.text === 'AbortController' && isGlobal(callee))
      return 'abortController';
    if (
      memberName(callee) === 'AbortController' &&
      ts.isIdentifier(callee.expression) &&
      browserGlobals.has(callee.expression.text) &&
      isGlobal(callee.expression)
    )
      return 'abortController';
  }

  function forwardsParameter(fn, operation) {
    const callee = unwrap(operation.expression);
    if (memberName(callee) !== 'focus') return false;
    const target = unwrap(callee.expression);
    return (
      ts.isIdentifier(target) &&
      fn.parameters.some(
        ({ name }) => ts.isIdentifier(name) && namedSymbol(name) === namedSymbol(target),
      )
    );
  }

  function resolveSymbol(symbol) {
    symbol = unalias(symbol);
    if (!symbol || resolutions.has(symbol)) return resolutions.get(symbol);
    // Alias cycles have no operation to attribute.
    resolutions.set(symbol, undefined);
    const declaration = symbol.valueDeclaration;
    if (!declaration) return;
    const path = sourcePath(root, declaration.getSourceFile());
    if (
      path.startsWith('../') ||
      !/\.tsx?$/.test(path) ||
      declaration.getSourceFile().isDeclarationFile
    )
      return;
    const fn = ts.isFunctionDeclaration(declaration)
      ? declaration
      : ts.isExportAssignment(declaration)
        ? unwrap(declaration.expression)
        : constBinding(declaration) && declaration.initializer
          ? unwrap(declaration.initializer)
          : undefined;
    if (!fn) return;
    if (!ts.isFunctionDeclaration(fn) && !ts.isFunctionExpression(fn) && !ts.isArrowFunction(fn)) {
      const alias = resolveExpression(fn);
      if (alias) resolutions.set(symbol, alias);
      return alias;
    }

    const known = helpers.get(`${path}:${symbol.name}`);
    // A newly introduced one-operation forwarder transfers the operation to its caller too.
    const operation = soleOperation(fn);
    const direct = operation && native(operation);
    const relay =
      operation &&
      ts.isCallExpression(operation) &&
      resolveExpression(operation.expression)?.metric;
    const metric =
      known ??
      relay ??
      (direct === 'focus' ? (forwardsParameter(fn, operation) ? direct : undefined) : direct);
    if (!metric) return;
    const result = { metric, operation };
    resolutions.set(symbol, result);
    return result;
  }

  function resolveExpression(expression) {
    return resolveSymbol(namedSymbol(unwrap(expression)));
  }

  function implementationMetric(node) {
    for (let parent = node.parent; parent; parent = parent.parent) {
      if (!ts.isFunctionLike(parent)) continue;
      const container = parent.parent;
      const name =
        parent.name ?? (ts.isVariableDeclaration(container) ? container.name : undefined);
      let symbol = name && namedSymbol(name);
      if (
        !symbol &&
        (ts.isExportAssignment(container) ||
          parent.modifiers?.some((modifier) => modifier.kind === ts.SyntaxKind.DefaultKeyword))
      ) {
        const source = checker.getSymbolAtLocation(parent.getSourceFile());
        if (source)
          symbol = checker.getExportsOfModule(source).find((item) => item.name === 'default');
      }
      const wrapper = resolveSymbol(symbol);
      return wrapper?.operation === node ? wrapper.metric : undefined;
    }
  }

  function inspect(node) {
    if (ts.isCallExpression(node) && node.expression.kind === ts.SyntaxKind.ImportKeyword) {
      const module = node.arguments[0] && namespace(node.arguments[0]);
      return [...exportedMetrics(module)].map((metric) => ({ metric, kind: 'unsupported' }));
    }
    const direct = native(node);
    const wrapper = ts.isCallExpression(node) && resolveExpression(node.expression);
    if (direct || wrapper) {
      const metric = wrapper?.metric ?? direct;
      return [
        {
          metric,
          primitive: !wrapper,
          kind:
            implementationMetric(node) === metric
              ? 'implementation'
              : wrapper
                ? 'wrapper'
                : 'native',
        },
      ];
    }

    if (
      !ts.isIdentifier(node) &&
      !ts.isPropertyAccessExpression(node) &&
      !ts.isElementAccessExpression(node)
    )
      return [];
    let expression = node;
    let parent = node.parent;
    while (parent && unwrap(parent) === node) {
      expression = parent;
      parent = parent.parent;
    }
    if (parent && ts.isShorthandPropertyAssignment(parent) && parent.name === node) {
      const target = resolveSymbol(checker.getShorthandAssignmentValueSymbol(parent));
      return target ? [{ metric: target.metric, kind: 'unsupported' }] : [];
    }
    if (
      !parent ||
      ts.isDeclarationName(node) ||
      ts.isImportSpecifier(parent) ||
      ts.isExportSpecifier(parent)
    )
      return [];
    if (ts.isQualifiedName(parent) || ts.isTypeQueryNode(parent)) return [];
    if (ts.isPropertyAccessExpression(parent) && parent.name === expression) return [];
    const target = resolveExpression(expression);
    if (
      (ts.isPropertyAccessExpression(parent) && parent.expression === expression) ||
      (ts.isElementAccessExpression(parent) &&
        parent.expression === expression &&
        memberName(parent) !== undefined)
    ) {
      return target ? [{ metric: target.metric, kind: 'unsupported' }] : [];
    }
    if (target) {
      if (ts.isCallExpression(parent) && parent.expression === expression) return [];
      if (ts.isExportAssignment(parent) && !parent.isExportEquals) return [];
      if (target.metric === 'focus' && isRefCallback(expression, parent))
        return [{ metric: 'focus', kind: 'wrapper' }];
      if (constBinding(parent) && parent.initializer === expression && ts.isIdentifier(parent.name))
        return [];
      return [{ metric: target.metric, kind: 'unsupported' }];
    }

    const metrics = exportedMetrics(namespace(expression));
    return [...metrics].map((metric) => ({ metric, kind: 'unsupported' }));
  }

  return inspect;
}

export function capabilityProgram(root, files, aliases = {}) {
  return ts.createProgram(files, {
    target: ts.ScriptTarget.ES2022,
    module: ts.ModuleKind.ESNext,
    moduleResolution: ts.ModuleResolutionKind.Bundler,
    jsx: ts.JsxEmit.Preserve,
    paths: Object.fromEntries(
      Object.entries(aliases).map(([key, paths]) => [
        key,
        paths.map((path) => resolve(root, '..', path)),
      ]),
    ),
    noLib: true,
    types: [],
  });
}
