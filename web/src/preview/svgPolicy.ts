import DOMPurify, { type Config } from 'dompurify';
import { isSvgHref, svgReference, validSvgValue } from './svgValues';

export const HTML_NS = 'http://www.w3.org/1999/xhtml';
const SVG_NS = 'http://www.w3.org/2000/svg';
const XLINK_NS = 'http://www.w3.org/1999/xlink';
const common =
  'id color fill fill-opacity fill-rule stroke stroke-width stroke-opacity stroke-linecap stroke-linejoin stroke-miterlimit stroke-dasharray stroke-dashoffset opacity transform clip-path clip-rule mask vector-effect';
const text =
  'x y dx dy font-family font-size font-style font-weight text-anchor dominant-baseline textLength lengthAdjust letter-spacing word-spacing';
const inheritance = 'gradientUnits gradientTransform spreadMethod href xlink:href';
const extras = {
  svg: 'x y width height viewBox preserveAspectRatio role',
  g: '',
  path: 'd',
  rect: 'x y width height rx ry',
  circle: 'cx cy r',
  ellipse: 'cx cy rx ry',
  line: 'x1 y1 x2 y2',
  polyline: 'points',
  polygon: 'points',
  text,
  tspan: text,
  defs: '',
  lineargradient: `x1 y1 x2 y2 ${inheritance}`,
  radialgradient: `cx cy r fx fy fr ${inheritance}`,
  stop: 'offset stop-color stop-opacity',
  clippath: 'clipPathUnits',
  mask: 'x y width height maskUnits maskContentUnits',
  pattern:
    'x y width height patternUnits patternContentUnits patternTransform viewBox preserveAspectRatio href xlink:href',
  title: '',
  desc: '',
};
const svgAttributes = new Map<string, Set<string>>();
const canonical = new Map<string, string>();
for (const [tag, extra] of Object.entries(extras)) {
  const attributes =
    tag === 'title' || tag === 'desc' ? [] : (common + ' ' + extra).trim().split(' ');
  svgAttributes.set(tag, new Set(attributes.map((attribute) => attribute.toLowerCase())));
  for (const attribute of attributes) canonical.set(attribute.toLowerCase(), attribute);
}

const gradients = ['lineargradient', 'radialgradient'];
const paintServers = [...gradients, 'pattern'];
const resources = new Set([...paintServers, 'clippath', 'mask']);
const descriptive = ['title', 'desc'];
const geometry = 'path rect circle ellipse line polyline polygon stop'.split(' ');
const tagOf = (node: Element) => node.localName.toLowerCase();

function insideSvg(element: Element) {
  for (let node: Element | null = element; node; node = node.parentElement)
    if (node.namespaceURI === SVG_NS) return true;
  return false;
}

function allowedElement(element: Element) {
  const tag = tagOf(element);
  if (!insideSvg(element)) return !svgAttributes.has(tag) && element.namespaceURI === HTML_NS;
  if (element.namespaceURI !== SVG_NS || !svgAttributes.has(tag)) return false;
  const parent = element.parentElement;
  if (parent?.namespaceURI !== SVG_NS) return true;
  const parentTag = tagOf(parent);
  if (descriptive.includes(parentTag)) return false;
  if (descriptive.includes(tag)) return true;
  if (gradients.includes(parentTag)) return tag === 'stop';
  if (geometry.includes(parentTag)) return false;
  return !['text', 'tspan'].includes(parentTag) || tag === 'tspan';
}

function referenceTypes(node: Element, name: string) {
  if (isSvgHref(name)) return tagOf(node) === 'pattern' ? ['pattern'] : gradients;
  if (name === 'clip-path') return ['clippath'];
  if (name === 'mask') return ['mask'];
  return paintServers;
}

function containsCycle(graph: Map<Element, Element[]>) {
  const visiting = new Set<Element>();
  const checked = new Set<Element>();
  function visit(node: Element): boolean {
    if (visiting.has(node)) return true;
    if (checked.has(node)) return false;
    visiting.add(node);
    if (graph.get(node)?.some(visit)) return true;
    visiting.delete(node);
    checked.add(node);
    return false;
  }
  return [...graph.keys()].some(visit);
}

function rewriteSvg(root: Element) {
  const nodes = [root, ...root.querySelectorAll('*')];
  if (
    nodes.filter((node) => resources.has(tagOf(node))).length > 128 ||
    (root.textContent?.length ?? 0) > 65536
  ) {
    root.remove();
    return true;
  }

  const ids = new Map<string, Element | null>();
  for (const node of nodes) {
    const id = node.getAttribute('id');
    if (id) ids.set(id, ids.has(id) ? null : node);
  }

  const graph = new Map<Element, Element[]>();
  const prefix = `svg-${crypto.randomUUID()}-`;
  const replacements: { node: Element; attribute: Attr; name: string; value: string }[] = [];
  let removed = false;
  for (const node of nodes) {
    for (const attribute of [...node.attributes]) {
      const name = attribute.name.toLowerCase();
      const reference = svgReference(name, attribute.value);
      const canonicalName = canonical.get(name) ?? name;
      if (name === 'id') {
        if (ids.get(attribute.value)) node.setAttribute(name, prefix + attribute.value);
        else {
          node.removeAttributeNode(attribute);
          removed = true;
        }
      } else if (reference) {
        const target = ids.get(reference);
        if (!target || !referenceTypes(node, name).includes(tagOf(target))) {
          node.removeAttributeNode(attribute);
          removed = true;
          continue;
        }
        let owner = node;
        while (owner !== root && !resources.has(tagOf(owner))) owner = owner.parentElement!;
        if (owner !== root) graph.set(owner, [...(graph.get(owner) ?? []), target]);
        const href = isSvgHref(name);
        replacements.push({
          node,
          attribute,
          name: href ? 'href' : canonicalName,
          value: href ? '#' + prefix + reference : `url(#${prefix}${reference})`,
        });
      } else if (attribute.name !== canonicalName) {
        replacements.push({ node, attribute, name: canonicalName, value: attribute.value });
      }
    }
  }
  if (containsCycle(graph)) {
    root.remove();
    return true;
  }
  // Clear legacy hrefs before normalizing so a node with both spellings is processed once.
  for (const { node, attribute } of replacements) node.removeAttributeNode(attribute);
  for (const { node, name, value } of replacements) node.setAttribute(name, value);
  return removed;
}

export function sanitizePreview(source: string, htmlTags: string[], htmlAttrs: string[]) {
  const purifier = DOMPurify(window);
  let removed = false;
  purifier.addHook('uponSanitizeElement', (node) => {
    if (node instanceof Element && !allowedElement(node)) {
      node.remove();
      removed = true;
    }
  });
  purifier.addHook('uponSanitizeAttribute', (node, event) => {
    const name = event.attrName.toLowerCase();
    if (!insideSvg(node)) {
      event.keepAttr &&= htmlAttrs.includes(name);
      return;
    }
    const namespace = node.getAttributeNode(event.attrName)?.namespaceURI;
    const allowedNamespace = !namespace || (name === 'xlink:href' && namespace === XLINK_NS);
    event.keepAttr &&=
      allowedNamespace &&
      svgAttributes.get(tagOf(node))?.has(name) === true &&
      validSvgValue(name, event.attrValue);
  });
  const config = {
    ALLOWED_TAGS: [...htmlTags, ...svgAttributes.keys(), '#text'],
    ALLOWED_ATTR: [...htmlAttrs, ...canonical.keys()],
    ALLOWED_NAMESPACES: [HTML_NS, SVG_NS],
    ALLOW_DATA_ATTR: false,
    ALLOW_ARIA_ATTR: false,
    RETURN_DOM_FRAGMENT: true,
    FORCE_BODY: true,
    KEEP_CONTENT: false,
    SANITIZE_DOM: true,
    SANITIZE_NAMED_PROPS: false,
    FORBID_TAGS:
      'script foreignobject animate animatetransform animatemotion set use image feimage filter iframe object embed math'.split(
        ' ',
      ),
  } satisfies Config;
  const fragment = purifier.sanitize(source, config);
  const [firstRemoval] = purifier.removed;
  // DOMPurify 3.5.0 removes its FORCE_BODY sentinel before walking user content.
  const sentinel =
    firstRemoval &&
    'element' in firstRemoval &&
    firstRemoval.element instanceof Element &&
    firstRemoval.element.namespaceURI === HTML_NS &&
    firstRemoval.element.localName === 'remove';
  removed = source.length > 0 && (removed || purifier.removed.length > (sentinel ? 1 : 0));
  const svg = [...fragment.querySelectorAll('*')].filter((node) => node.namespaceURI === SVG_NS);
  const roots = svg.filter(
    (node) => node.localName === 'svg' && !node.parentElement?.closest('svg'),
  );
  if (svg.length > 2048 || roots.length > 64) {
    roots.forEach((root) => root.remove());
    removed = true;
  } else {
    for (const root of roots) if (rewriteSvg(root)) removed = true;
  }
  return { fragment, removed };
}
