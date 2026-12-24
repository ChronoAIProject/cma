import { readFileSync, readdirSync, statSync, writeFileSync } from 'node:fs';
import { join, posix } from 'node:path';
import { fileURLToPath } from 'node:url';
import ts from 'typescript';

const application = 'the files directly in src';
// Every directory of web/src from the lowest to the highest line. Code imports only from lower
// lines. Directories on one line may import each other, except features.
const foundation = [
  ['api-client'],
  ['api'],
  ['vocabulary', 'ui', 'brand', 'assets', 'theme', 'styles'],
  ['state', 'routing'],
  ['data'],
  ['auth'],
];
const features = [
  ['funding'],
  ['connections', 'landing', 'preview', 'profiles', 'usage'],
  ['sandbox'],
  ['preparation'],
  ['agent'],
  ['create'],
  ['resources'],
  ['bots', 'documents', 'operator', 'profile', 'public', 'services', 'trigger-publisher'],
];
const rank = new Map(
  [...foundation, ...features, ['shell'], [application]].flatMap((line, index) =>
    line.map((directory) => [directory, index]),
  ),
);
const isFeature = new Set(features.flat());
// CLAUDE.md section 7 also keeps the code of these lower directories out. Their types are allowed.
const excluded = {
  ui: 'api-client',
  vocabulary: 'api-client',
  state: 'api-client',
  routing: 'api-client',
  data: 'ui',
};
const testSupport =
  /(?:^|\/)(?:tests?|dev-catalogue)\/|(?:^|[./])(?:test|fixtures?|testFixtures?|test-support)\./;

export const parts = ['order', 'private', 'cycle'];
export const defaultSource = fileURLToPath(new URL('../src/', import.meta.url));
export const listPath = fileURLToPath(
  new URL('./eslint/import-direction-baseline.json', import.meta.url),
);

/** Tests and the development catalogue mount code from every layer. */
export function isChecked(file) {
  return /\.tsx?$/.test(file) && !testSupport.test(file);
}

function directoryOf(file) {
  return file.includes('/') ? file.slice(0, file.indexOf('/')) : application;
}

function judge(from, to, kind) {
  if (/\.tsx?$/.test(to) && !isChecked(to))
    return { part: 'order', why: 'Only tests and the catalogue use test support' };
  const [source, target] = [directoryOf(from), directoryOf(to)];
  if (source === target) return undefined;
  if (!rank.has(source)) return { part: 'order', why: `Give src/${source} a place in the order` };
  if (!rank.has(target)) return { part: 'order', why: `Give src/${target} a place in the order` };
  if (rank.get(target) > rank.get(source))
    return { part: 'order', why: `${source} is below ${target} and must not import it` };
  if (rank.get(target) === rank.get(source) && isFeature.has(source))
    return { part: 'order', why: `${source} and ${target} are features of the same line` };
  if (excluded[source] === target && kind !== 'types')
    return { part: 'order', why: `${source} may use only types from ${target}` };
  // A page needs its own chunk. Its index.ts would add the rest of the feature to that chunk.
  if (source === application && kind === 'dynamic') return undefined;
  if (isFeature.has(target) && !/^[^/]+\/index\.tsx?$/.test(to))
    return { part: 'private', why: `Import ${target} only through its index.ts` };
  return undefined;
}

/** Reads the imports of one file. `import { type A }` still loads its module, so it is no type import. */
function importsOf(file, text) {
  const tree = ts.createSourceFile(file, text, ts.ScriptTarget.Latest);
  const found = [];
  const add = (node, kind) =>
    found.push({
      kind,
      specifier: node && ts.isStringLiteralLike(node) ? node.text : undefined,
      start: node ? ts.skipTrivia(text, node.pos) : 0,
    });
  for (const node of tree.statements) {
    if (ts.isImportDeclaration(node))
      add(node.moduleSpecifier, node.importClause?.isTypeOnly ? 'types' : 'static');
    else if (ts.isExportDeclaration(node) && node.moduleSpecifier)
      add(node.moduleSpecifier, node.isTypeOnly ? 'types' : 'static');
  }
  if (/\bimport\s*[(/]/.test(text)) {
    const visit = (node) => {
      if (ts.isCallExpression(node) && node.expression.kind === ts.SyntaxKind.ImportKeyword)
        add(node.arguments[0], 'dynamic');
      else if (ts.isImportTypeNode(node) && ts.isLiteralTypeNode(node.argument))
        add(node.argument.literal, 'types');
      ts.forEachChild(node, visit);
    };
    visit(tree);
  }
  return found;
}

export function importDirection({ source = defaultSource, list = readList() } = {}) {
  const isFile = (path) => statSync(join(source, path), { throwIfNoEntry: false })?.isFile();
  const read = (file) => readFileSync(join(source, file), 'utf8');
  const resolved = new Map();
  let graph;

  /** The file under src that an import names, or undefined for a package or a file outside src. */
  function resolve(from, specifier) {
    if (specifier === '@cma/client') return 'api-client/index.ts';
    if (!specifier.startsWith('.')) return undefined;
    const path = posix.join(posix.dirname(from), specifier.replace(/\?.*$/, ''));
    if (path.startsWith('..')) return undefined;
    if (!resolved.has(path)) {
      const base = path.replace(/\.js$/, '');
      const candidates = [
        path,
        ...['.ts', '.tsx', '/index.ts', '/index.tsx'].map((end) => base + end),
      ];
      resolved.set(path, candidates.find(isFile) ?? path);
    }
    return resolved.get(path);
  }

  function loads(from, imports) {
    return imports
      .filter(({ kind, specifier }) => kind === 'static' && specifier)
      .map(({ specifier }) => resolve(from, specifier))
      .filter((to) => to && isChecked(to));
  }

  function files() {
    return readdirSync(source, { recursive: true })
      .map((file) => file.replaceAll('\\', '/'))
      .filter((file) => isChecked(file) && isFile(file))
      .sort();
  }

  /** The shortest way from one module to another through the modules that they load. */
  function route(from, to) {
    graph ??= new Map(files().map((file) => [file, loads(file, importsOf(file, read(file)))]));
    const previous = new Map([[from, undefined]]);
    for (const file of previous.keys()) {
      if (file === to) {
        const steps = [];
        for (let step = file; step; step = previous.get(step)) steps.unshift(step);
        return steps;
      }
      for (const next of graph.get(file) ?? []) if (!previous.has(next)) previous.set(next, file);
    }
    return undefined;
  }

  /** Every violation in one file, whether the list allows it or not. */
  function violations(file, text) {
    const found = new Map();
    const add = (part, to, kind, why, start) => {
      const known = found.get(`${part} ${to}`);
      if (known && (known.kind !== 'types' || kind === 'types')) return;
      const entry = `${file} -> ${to}${kind === 'types' ? ' (types)' : ''}`;
      found.set(`${part} ${to}`, { part, kind, entry, why, start });
    };
    for (const { kind, specifier, start } of importsOf(file, text)) {
      if (specifier === undefined) {
        add('order', '(unknown)', kind, 'Write the module of import() as plain text', start);
        continue;
      }
      const to = resolve(file, specifier);
      if (!to) continue;
      const verdict = judge(file, to, kind);
      if (verdict) add(verdict.part, to, kind, verdict.why, start);
      const back = kind === 'static' && isChecked(to) && route(to, file);
      if (back)
        add('cycle', to, kind, `This closes a cycle: ${[file, ...back].join(' -> ')}`, start);
    }
    return [...found.values()];
  }

  const listed = new Map();
  for (const part of parts) {
    for (const entry of list[part]) {
      const file = entry.split(' -> ')[0];
      listed.set(file, [...(listed.get(file) ?? []), { part, entry }]);
    }
  }

  return {
    violations,
    /** New violations of one file, and its entries that are no longer needed. */
    problems(file, text) {
      if (!isChecked(file)) return [];
      const found = violations(file, text);
      const allowed = listed.get(file) ?? [];
      const same = (a) => (b) => a.part === b.part && a.entry === b.entry;
      const fresh = found.filter((item) => !allowed.some(same(item)));
      // The list describes saved files. An editor or a test may pass a text that is not saved.
      if (!allowed.length || text !== read(file)) return fresh;
      return [
        ...fresh,
        ...allowed
          .filter((item) => !found.some(same(item)))
          .map(({ part, entry }) => ({ part, entry, stale: true, start: 0 })),
      ];
    },
    /** Files that the list names and the check would never visit. */
    unchecked: () => [...listed.keys()].filter((file) => !isChecked(file) || !isFile(file)),
    current() {
      const all = files().flatMap((file) => violations(file, read(file)));
      return Object.fromEntries(
        parts.map((part) => [
          part,
          all
            .filter((item) => item.part === part)
            .map(({ entry }) => entry)
            .sort(),
        ]),
      );
    },
  };
}

export function readList() {
  return JSON.parse(readFileSync(listPath, 'utf8'));
}

const size = (list) => parts.reduce((total, part) => total + list[part].length, 0);

/** Moved files rename their entries. The list as a whole never grows. */
export function shorterList(before, after) {
  if (size(after) > size(before))
    throw new Error(`The list may only get shorter (${size(before)} to ${size(after)})`);
  return after;
}

function main(option) {
  if (option && option !== '--update') throw new Error('Usage: import-direction.mjs [--update]');
  const before = readList();
  const after = importDirection({ list: before }).current();
  for (const part of parts) {
    console.log(`${part}: ${after[part].length} (list ${before[part].length})`);
    for (const entry of after[part].filter((item) => !before[part].includes(item)))
      console.log(`  not in the list: ${entry}`);
  }
  if (option) writeFileSync(listPath, `${JSON.stringify(shorterList(before, after), null, 2)}\n`);
}

if (process.argv[1] === fileURLToPath(import.meta.url)) {
  try {
    main(process.argv[2]);
  } catch (error) {
    console.error(`import direction: ${error.message}`);
    process.exitCode = 1;
  }
}
