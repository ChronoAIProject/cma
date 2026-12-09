function staticString(node) {
  if (node.type === 'Literal' && typeof node.value === 'string') return node.value;
  if (node.type === 'TemplateLiteral' && node.expressions.length === 0)
    return node.quasis[0].value.cooked;
}

function directlyImportedName(node) {
  const parent = node.parent.type === 'AwaitExpression' ? node.parent : node;
  const member = parent.parent;
  if (member.type !== 'MemberExpression' || member.object !== parent) return undefined;
  if (!member.computed && member.property.type === 'Identifier') return member.property.name;
  return staticString(member.property);
}

export const noRestrictedDynamicImports = {
  meta: {
    type: 'problem',
    schema: [
      {
        type: 'array',
        items: {
          type: 'object',
          required: ['regex', 'message'],
          properties: {
            regex: { type: 'string' },
            message: { type: 'string' },
            allowImportNames: { type: 'array', items: { type: 'string' } },
          },
          additionalProperties: false,
        },
      },
    ],
    messages: { restricted: 'Restricted dynamic import of "{{specifier}}". {{message}}' },
  },
  create(context) {
    const boundaries = context.options[0].map((pattern) => ({
      ...pattern,
      matcher: new RegExp(pattern.regex),
    }));
    return {
      ImportExpression(node) {
        const specifier = staticString(node.source);
        if (specifier === undefined) return;
        for (const { matcher, message, allowImportNames } of boundaries) {
          if (!matcher.test(specifier) || allowImportNames?.includes(directlyImportedName(node)))
            continue;
          context.report({ node, messageId: 'restricted', data: { specifier, message } });
        }
      },
    };
  },
};
