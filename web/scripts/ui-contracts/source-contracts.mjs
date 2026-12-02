import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { resolve } from 'node:path';
import ts from 'typescript';
import { contracts, guardRules, migrated } from './inventory.mjs';

const importsFor = {
  useFocusRecovery: [['useFocusRecovery', /\/ui\/focus\/useFocusRecovery\.[tj]sx?$/]],
  useAsyncAction: [['ActionButton', /\/ui\/actions\/ActionButton\.[tj]sx?$/]],
  AsyncStatus: [['AsyncStatus', /\/ui\/AsyncStatus\.[tj]sx?$/]],
  FormField: [['FormField', /\/ui\/forms\/FormField\.[tj]sx?$/]],
  publicVocabulary: [
    ['statusLabel', /\/vocabulary\/status\.[tj]sx?$/],
    ['refusalSentence', /\/vocabulary\/errors\.[tj]sx?$/],
  ],
  'Modal/usePlateFocus': [
    ['Modal', /\/ui\/Modal\.[tj]sx?$/],
    ['usePlateFocus', /\/ui\/plate\.[tj]sx?$/],
    ['usePlateBranch', /\/ui\/plate\.[tj]sx?$/],
  ],
  useRovingCollection: [['useRovingCollection', /\/ui\/collection\/useRovingCollection\.[tj]sx?$/]],
  RouteBoundary: [['RouteBoundary', /\/routing\/RouteBoundary\.[tj]sx?$/]],
  useOperatorRecords: [['useOperatorRecords', /\/data\/operatorRecords\.ts$/]],
  useUsageSandboxPage: [['useUsageSandboxPage', /\/data\/usageMembers\.ts$/]],
};

function descendants(node, predicate) {
  return (
    predicate(node) ||
    ts.forEachChild(node, (child) => (descendants(child, predicate) ? true : undefined)) === true
  );
}

function entryNode(source, name) {
  if (name === undefined) return source;
  let found;
  descendants(source, (node) => {
    if (
      (ts.isFunctionDeclaration(node) || ts.isVariableDeclaration(node)) &&
      node.name?.getText(source) === name
    ) {
      found = node;
      return true;
    }
    return false;
  });
  return found;
}

function uses(node, checker, matches) {
  return descendants(node, (child) => {
    let expression;
    if (ts.isCallExpression(child)) expression = child.expression;
    if (ts.isJsxOpeningElement(child) || ts.isJsxSelfClosingElement(child))
      expression = child.tagName;
    if (!expression) return false;
    const symbol = checker.getSymbolAtLocation(expression);
    if (!symbol || !(symbol.flags & ts.SymbolFlags.Alias)) return false;
    const imported = checker.getAliasedSymbol(symbol);
    return (
      imported.declarations?.some((declaration) =>
        matches(imported.name, declaration.getSourceFile().fileName.replaceAll('\\', '/')),
      ) === true
    );
  });
}

export function verifyContractSources(root, data = contracts) {
  const entries = migrated(data);
  const config = ts.readConfigFile(resolve(root, 'tsconfig.json'), ts.sys.readFile);
  assert.ok(!config.error, 'Could not load the Web tsconfig');
  const { options } = ts.parseJsonConfigFileContent(config.config, ts.sys, root);
  const program = ts.createProgram(
    entries.map(({ source }) => resolve(root, source)),
    options,
  );
  const checker = program.getTypeChecker();
  for (const entry of entries) {
    const path = resolve(root, entry.source);
    const file = program.getSourceFile(path);
    assert.ok(file, `Missing migrated source ${entry.id}`);
    assert.ok(!file.parseDiagnostics.length, `Invalid migrated source ${entry.id}`);
    const scope = entryNode(file, entry.entry);
    assert.ok(scope, `Missing migrated entry ${entry.id}`);
    if (entry.checks.some((check) => Object.hasOwn(guardRules, check))) {
      const source = readFileSync(path, 'utf8');
      assert.doesNotMatch(
        source,
        /(?:\/\/|\/\*)\s*(?:eslint(?:-\w+)*\s|global\s)/,
        `Inline lint directive in ${entry.id}`,
      );
    }
    if (entry.owner) {
      const owner = entries.find(({ id }) => id === entry.owner);
      const ownerFile = program.getSourceFile(resolve(root, owner.source));
      const ownerEntry = ownerFile && entryNode(ownerFile, owner.entry);
      assert.ok(
        ownerEntry &&
          uses(ownerEntry, checker, (name, filename) => name === entry.entry && filename === path),
        `Missing render of delegated entry ${entry.id}`,
      );
    } else if (Object.hasOwn(importsFor, entry.primitive)) {
      assert.ok(
        uses(scope, checker, (name, filename) =>
          importsFor[entry.primitive].some(
            ([expected, location]) => expected === name && location.test(filename),
          ),
        ),
        `Missing primitive import or usage for ${entry.id}`,
      );
    }
  }
}
