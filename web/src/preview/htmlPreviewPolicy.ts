import { HTML_NS, sanitizePreview } from './svgPolicy';

const tags =
  'html head body style h1 h2 h3 h4 h5 h6 p div span a b strong i em u s small sub sup mark br hr pre code blockquote q abbr time article section main aside header footer nav figure figcaption ul ol li dl dt dd table caption colgroup col thead tbody tfoot tr th td img';
const attributes =
  'id class style title alt src width height colspan rowspan scope datetime lang dir role';
const rasterImage = /^data:image\/(?:png|jpeg|gif|webp);base64,[A-Za-z0-9+/]+={0,2}$/i;

export function withinStyleRuleBudget(rules: CSSRuleList, limit: number) {
  const pending = [rules];
  let count = 0;
  for (let list = pending.pop(); list; list = pending.pop()) {
    count += list.length;
    if (count > limit) return false;
    for (const rule of list) {
      const children = (rule as CSSRule & { readonly cssRules?: CSSRuleList }).cssRules;
      if (children?.length) pending.push(children);
    }
  }
  return true;
}

export function renderStaticHtml(source: string) {
  const clean = sanitizePreview(source, tags.split(' '), attributes.split(' '));
  let { removed } = clean;
  const { fragment } = clean;
  const elements = [...fragment.querySelectorAll('*')];
  if (elements.length > 5000) throw new Error('Preview has too many elements');
  const sheet = new CSSStyleSheet();
  const styles = [...fragment.querySelectorAll('style')].filter(
    (style) => style.namespaceURI === HTML_NS,
  );
  sheet.replaceSync(styles.map((style) => style.textContent).join('\n'));
  if (!withinStyleRuleBudget(sheet.cssRules, 2000))
    throw new Error('Preview has too many style rules');
  styles.forEach((style) => style.remove());
  for (const element of elements) {
    if (!(element instanceof HTMLElement) || element.namespaceURI !== HTML_NS) continue;
    const src = element.getAttribute('src');
    if (src !== null && (element.localName !== 'img' || !rasterImage.test(src))) {
      element.removeAttribute('src');
      removed = true;
    }
    const css = element.getAttribute('style');
    if (css !== null) {
      element.removeAttribute('style');
      element.style.cssText = css;
    }
  }
  if (!fragment.textContent?.trim() && !fragment.childElementCount)
    return removed ? 'filtered-empty' : 'empty';
  const motion = new CSSStyleSheet();
  motion.replaceSync(
    '@media (prefers-reduced-motion: reduce) { *, *::before, *::after { animation: none !important; transition: none !important; } }',
  );
  document.adoptedStyleSheets = [sheet, motion];
  document.body.replaceChildren(fragment);
  return removed ? 'filtered' : 'rendered';
}
