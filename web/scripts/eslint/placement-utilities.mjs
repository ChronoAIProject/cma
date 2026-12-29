import postcss from 'postcss';

/** What a caller may set on a shared control: margin, inline size, and its place in the parent. */
const placed =
  /^(?:margin|(?:min-|max-)?(?:width|inline-size)|position|inset|top|right|bottom|left|order|flex(?:-(?:grow|shrink|basis))?|(?:align|justify|place)-self|grid-(?:row|column|area))(?:$|-(?:inline|block|top|right|bottom|left|start|end))/;

/** The properties that a utility sets on the element itself, not on its children. */
function properties(css) {
  const found = [];
  postcss.parse(css).walkRules((rule) => {
    if (/[\s>+~]/.test(rule.selector)) return;
    rule.each((node) => {
      if (node.type === 'decl' && !node.prop.startsWith('--')) found.push(node.prop);
    });
  });
  return found;
}

/**
 * Regular expressions for utilities, by the properties they set. They are read from the CSS that
 * Tailwind makes, so no name is missing: `w-10`, `inline-10` and `container` all set a width.
 */
export function placementUtilities(designSystem) {
  const names = [
    ...designSystem.getClassList().map(([name]) => name),
    // The class list leaves out older spellings such as `start-1`.
    ...designSystem.utilities
      .keys('functional')
      .flatMap((root) => [root, `${root}-1`, `${root}-[1px]`]),
  ];
  const sheets = designSystem.candidatesToCss(names);
  const utilities = names.flatMap((name, index) => {
    if (!sheets[index]) return [];
    const [{ kind, root }] = designSystem.parseCandidate(name);
    return [{ kind, root, sets: properties(sheets[index]) }];
  });
  const named = (kind, include) => [
    ...new Set(
      utilities
        .filter((utility) => utility.kind === kind && include(utility))
        .map(({ root }) => root),
    ),
  ];
  const either = (open, fixed) =>
    [...(open.length ? [`(?:${open.join('|')})(?:-\\S+)?`] : []), ...fixed].join('|');
  function pattern(matches) {
    const open = named('functional', ({ sets }) => matches(sets));
    // `flex-2` sets the size in the parent. `flex`, `flex-col` and `inset-shadow-lg` do not.
    const other = ({ root, sets }) =>
      !matches(sets) && open.some((start) => root === start || root.startsWith(`${start}-`));
    const others = either(named('functional', other), named('static', other));
    return `(?!(?:${others})$)(?:${either(
      open,
      named('static', ({ sets }) => matches(sets)),
    )})`;
  }
  const isPlaced = (property) => placed.test(property);
  return {
    /** Sets nothing else, so a caller may use it. */
    layout: pattern((sets) => sets.length > 0 && sets.every(isPlaced)),
    /** The same without margins. */
    position: pattern(
      (sets) => sets.length > 0 && sets.every((name) => isPlaced(name) && !/^margin/.test(name)),
    ),
    /** Sets such a property among others, as `size-8` does. */
    touching: pattern((sets) => sets.some(isPlaced)),
  };
}
