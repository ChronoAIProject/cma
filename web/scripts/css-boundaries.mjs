import { execFileSync } from 'node:child_process';
import { readdirSync, readFileSync } from 'node:fs';
import { dirname, join, relative, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';
import postcss from 'postcss';

const root = fileURLToPath(new URL('../../', import.meta.url));
const source = join(root, 'web/src');
const globalCeiling = 136;
const isModule = (file) => file.endsWith('.module.css');
const isGlobal = (file) => file.endsWith('.css') && !isModule(file);
const cssText = /\\[\s\S]|"(?:\\[\s\S]|[^"\\])*"|'(?:\\[\s\S]|[^'\\])*'|\/\*[\s\S]*?\*\//g;

function unquoted(text) {
  return text.replace(cssText, (part) => (part.startsWith('\\') ? part : ''));
}

function git(...args) {
  return execFileSync('git', args, {
    cwd: root,
    encoding: 'utf8',
    stdio: ['ignore', 'pipe', 'pipe'],
  });
}

function checkCss(file, report) {
  const css = postcss.parse(readFileSync(file, 'utf8'), { from: relative(root, file) });
  if (isModule(file)) {
    css.walkRules((rule) => {
      const selector = unquoted(rule.selector);
      if (/(?<!\\):global\b(?![-\\])/i.test(selector)) report(rule, 'module-global-selector');
      if (/(?<!\\):(?:import|export)\b(?![-\\])/i.test(selector)) report(rule, 'module-icss');
      // Consume escaped punctuation before looking for an attribute opener.
      if (
        selector.match(/\\[\s\S]|\[\s*[^\s~^$*=\\\]]*\\/g)?.some((part) => part.startsWith('['))
      ) {
        report(rule, 'module-attribute-name-escape');
      }
      if (/\[\s*(?:(?:\*|[\w-]+)?\|)?class\s*~=/i.test(selector)) {
        report(rule, 'module-class-attribute');
      }
    });
    css.walkDecls(/^(composes|compose-with)$/i, (decl) => {
      // Vite's CSS Modules loader handles each comma-separated composition.
      for (const value of decl.value.split(',')) {
        if (/(?:^|\s)global\(/i.test(value)) {
          report(decl, 'module-compose-directory');
          break;
        }
        if (!/(?:^|\s)from\s/i.test(value)) continue;
        const path = /(?:^|\s)from\s+(['"])(.*?)\1\s*$/i.exec(value)?.[2];
        if (
          !path ||
          !/^\.\.?\//.test(path) ||
          !isModule(path) ||
          dirname(resolve(dirname(file), path)) !== dirname(file)
        ) {
          report(decl, 'module-compose-directory');
          break;
        }
      }
    });
  }
  css.walkDecls((decl) => {
    // An escape in a property name can hide the border or outline prefix.
    if (!decl.prop.startsWith('--') && decl.prop.includes('\\')) {
      report(decl, 'declaration-property-escape');
    }
    if (!/^(border|outline)/i.test(decl.prop)) return;
    const value = unquoted(decl.value);
    if (value.includes('\\')) report(decl, 'border-outline-value-escape');
    if (/--dsw-alias-label-[\w-]+/.test(value)) report(decl, 'border-outline-label-token');
  });
}

function main(base) {
  if (!base || process.argv.length !== 3)
    throw new Error('Usage: css-boundaries.mjs <comparison-base>');
  const revision = git('rev-parse', '--verify', '--end-of-options', base + '^{commit}').trim();
  const baseline = git('ls-tree', '-r', '-z', '--name-only', revision, '--', 'web/src').split('\0');
  if (baseline.length === 1) throw new Error('Comparison base has no tracked web/src tree');
  const files = readdirSync(source, { recursive: true, withFileTypes: true })
    .filter((entry) => !entry.isDirectory() && entry.name.endsWith('.css'))
    .map((entry) => join(entry.parentPath, entry.name))
    .sort();
  const baseCount = baseline.filter(isGlobal).length;
  const count = files.filter(isGlobal).length;
  if (count > Math.min(globalCeiling, baseCount)) {
    console.error(
      `web/src: global-css-count (${count} files, base ${baseCount}, ceiling ${globalCeiling})`,
    );
    process.exitCode = 1;
  }
  // Tailwind replaces both kinds of sheet, so neither count may grow.
  const baseModules = baseline.filter(isModule).length;
  const modules = files.filter(isModule).length;
  if (modules > baseModules) {
    console.error(`web/src: module-css-count (${modules} files, base ${baseModules})`);
    process.exitCode = 1;
  }
  for (const file of files) {
    checkCss(file, (node, rule) => {
      console.error(`${relative(root, file)}:${node.source.start.line}: ${rule}`);
      process.exitCode = 1;
    });
  }
  if (!process.exitCode) {
    console.log(
      `css boundaries: ${count} global files (base ${baseCount}, ceiling ${globalCeiling}), ` +
        `${modules} modules (base ${baseModules})`,
    );
  }
}

try {
  main(process.argv[2]);
} catch (error) {
  console.error('css boundaries: ' + error.message);
  process.exitCode = 1;
}
