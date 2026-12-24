import { relative } from 'node:path';
import { defaultSource, importDirection } from '../import-direction.mjs';

export function importDirectionRule(source = defaultSource, direction = importDirection()) {
  const unchecked = direction.unchecked();
  if (unchecked.length)
    throw new Error(
      `import-direction-baseline.json names files that are gone: ${unchecked.join(', ')}. ` +
        'Run node scripts/import-direction.mjs --update.',
    );
  return {
    meta: {
      type: 'problem',
      schema: [],
      messages: {
        order: '{{why}}. ({{entry}})',
        private: '{{why}}. ({{entry}})',
        cycle: '{{why}}.',
        stale:
          'Remove "{{entry}}" from the {{part}} list in import-direction-baseline.json. ' +
          'After moving files, run node scripts/import-direction.mjs --update.',
      },
    },
    create(context) {
      const file = relative(source, context.physicalFilename).replaceAll('\\', '/');
      if (file.startsWith('..')) return {};
      return {
        Program() {
          const { sourceCode } = context;
          for (const { part, entry, why, stale, start } of direction.problems(
            file,
            sourceCode.text,
          ))
            context.report({
              loc: sourceCode.getLocFromIndex(start),
              messageId: stale ? 'stale' : part,
              data: { part, entry, why },
            });
        },
      };
    },
  };
}

export default importDirectionRule();
