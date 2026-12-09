import DOMPurify from 'dompurify';

const tags =
  'html head body style h1 h2 h3 h4 h5 h6 p div span a b strong i em u s small sub sup mark br hr pre code blockquote q abbr time article section main aside header footer nav figure figcaption ul ol li dl dt dd table caption colgroup col thead tbody tfoot tr th td img';
const attributes =
  'id class style title alt src width height colspan rowspan scope datetime lang dir role';
const rasterImage = /^data:image\/(?:png|jpeg|gif|webp);base64,[A-Za-z0-9+/]+={0,2}$/i;

export function renderStaticHtml(source: string) {
  const html = DOMPurify.sanitize(source, {
    WHOLE_DOCUMENT: true,
    RETURN_DOM: true,
    ALLOWED_TAGS: tags.split(' '),
    ALLOWED_ATTR: attributes.split(' '),
    ALLOW_DATA_ATTR: false,
    ADD_FORBID_CONTENTS: ['form', 'svg', 'math', 'noscript', 'script', 'template'],
  });
  let removed = DOMPurify.removed.length > 0;
  const elements = [...html.querySelectorAll('*'), html];
  if (elements.length > 5000) throw new Error('Preview has too many elements');
  const sheet = new CSSStyleSheet();
  const styles = [...html.querySelectorAll('style')];
  sheet.replaceSync(styles.map((style) => style.textContent).join('\n'));
  if (sheet.cssRules.length > 2000) throw new Error('Preview has too many style rules');
  styles.forEach((style) => style.remove());
  for (const element of elements) {
    const src = element.getAttribute('src');
    if (src !== null && (element.localName !== 'img' || !rasterImage.test(src))) {
      element.removeAttribute('src');
      removed = true;
    }
    const css = element.getAttribute('style');
    if (css !== null) {
      element.removeAttribute('style');
      if (element instanceof HTMLElement || element instanceof SVGElement)
        element.style.cssText = css;
    }
  }
  const body = html.querySelector('body');
  if (!body || (!body.textContent?.trim() && !body.childElementCount)) return 'empty';
  const motion = new CSSStyleSheet();
  motion.replaceSync(
    '@media (prefers-reduced-motion: reduce) { *, *::before, *::after { animation: none !important; transition: none !important; } }',
  );
  document.adoptedStyleSheets = [sheet, motion];
  document.body.replaceWith(body);
  return removed ? 'filtered' : 'rendered';
}
