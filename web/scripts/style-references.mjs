import postcss from 'postcss';

const references = (value) => [...value.matchAll(/var\(\s*(--[\w-]+)/g)].map((match) => match[1]);

/**
 * CMA's theme tokens resolve on body. React Flow's stylesheet instead defines
 * local defaults and optional overrides with var() fallbacks inside its canvas.
 * Identify that API from the pinned dependency, never from a name prefix. Only
 * uses confined to Flow selectors move to the rendered-canvas check; a use
 * elsewhere, an unknown name, or a CMA alias still has the body contract.
 */
export function styleReferences(css, flowCss, scopedDefaults = []) {
  const flowNames = new Set(references(flowCss));
  const body = new Set();
  const flow = new Set();
  const sheet = postcss.parse(css);
  sheet.walkAtRules((rule) => {
    for (const name of references(rule.params)) body.add(name);
  });
  sheet.walkDecls((declaration) => {
    const rule = declaration.parent;
    const inFlow =
      rule.type === 'rule' &&
      rule.selectors.every(
        (selector) =>
          /^(?:\.delivery-flow\s+)?\.react-flow(?:__[\w-]+)?(?=[\s.#[:>]|$)/.test(selector) &&
          !/[+~]/.test(selector),
      );
    for (const name of references(declaration.value)) {
      (inFlow && flowNames.has(name) ? flow : body).add(name);
    }
  });
  // Keep the original complete inventory, including any non-declaration use.
  for (const name of references(css)) {
    if (!flow.has(name)) body.add(name);
  }
  for (const name of body) flow.delete(name);
  const missingFallback = new Set(
    [...css.matchAll(/var\(\s*(--[\w-]+)\s*(?:\)|,\s*\))/g)].map((match) => match[1]),
  );
  for (const name of scopedDefaults) {
    if (!missingFallback.has(name)) body.delete(name);
  }
  // Tailwind connects its utilities with these. Where none of them sets the value, it comes from
  // the registration or from the fallback, which may be empty.
  const initial = new Set();
  sheet.walkAtRules('property', (rule) => {
    if (rule.nodes.some((node) => node.prop === 'initial-value')) initial.add(rule.params);
  });
  const withoutFallback = new Set(
    [...css.matchAll(/var\(\s*(--tw-[\w-]+)\s*\)/g)].map((match) => match[1]),
  );
  for (const name of body) {
    if (name.startsWith('--tw-') && (initial.has(name) || !withoutFallback.has(name)))
      body.delete(name);
  }
  return { body: [...body].sort(), flow: [...flow].sort() };
}

/**
 * A utility is as strong as a page's own rule, so the order of the sheets decides between them:
 * `app.css` comes first in the first linked sheet and nowhere else. `transition-control` stands
 * for it here, because only `app.css` defines that name.
 */
export function utilityOrder(html, sheets) {
  const linked = /<link\b[^>]*\brel="stylesheet"[^>]*>/.exec(html)?.[0] ?? '';
  const problems = [];
  for (const [name, css] of Object.entries(sheets)) {
    const last = css.lastIndexOf('.transition-control');
    if (!linked.includes(name)) {
      if (last >= 0) problems.push(`${name} repeats the utilities after the page sheets`);
      continue;
    }
    if (last < 0) problems.push(`${name} is linked first and has no utilities`);
    else if (last > css.search(/[{;]\s*--dsw-[\w-]+\s*:/))
      problems.push(`${name} has other rules before the utilities`);
    postcss.parse(css).walkDecls(/^margin/, ({ parent }) => {
      if (/^:where\([^)]*\bbase\\:/.test(parent.selector ?? ''))
        problems.push(`${parent.selector} loses to the margin reset`);
    });
  }
  return problems;
}
