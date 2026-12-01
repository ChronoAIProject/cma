import ts from 'typescript';
import { wireEnumCopy } from './wire-enum-copy.ts';

const copyAttributes = new Set([
  'alt',
  'aria-label',
  'aria-description',
  'aria-valuetext',
  'title',
  'placeholder',
  'description',
  'label',
]);

export const noWireEnumInUi = {
  meta: {
    type: 'problem',
    schema: [],
    messages: {
      mapValue: 'Render this API enum through its public vocabulary.',
    },
  },
  create(context) {
    const { program, esTreeNodeToTSNodeMap } = context.sourceCode.parserServices;
    const checker = program.getTypeChecker();
    return {
      JSXExpressionContainer(node) {
        if (node.parent.type === 'JSXAttribute' && !copyAttributes.has(node.parent.name.name))
          return;
        const expression = esTreeNodeToTSNodeMap.get(node.expression);
        if (!ts.isExpression(expression)) return;
        const source = expression.getSourceFile();
        const position = (offset) => {
          const { line, character } = source.getLineAndCharacterOfPosition(offset);
          return { line: line + 1, column: character };
        };
        for (const token of wireEnumCopy(expression, checker)) {
          context.report({
            loc: { start: position(token.getStart()), end: position(token.getEnd()) },
            messageId: 'mapValue',
          });
        }
      },
    };
  },
};
