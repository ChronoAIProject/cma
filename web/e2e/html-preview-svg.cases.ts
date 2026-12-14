export interface SvgChecks {
  readonly pixels?: readonly (readonly [number, number, readonly [number, number, number]])[];
  readonly tags: readonly string[];
  readonly gradient?: 'horizontal' | 'radial';
  readonly ink?: boolean;
}

interface SvgCase {
  readonly id: string;
  readonly kind: 'negative' | 'positive';
  readonly html: string;
  readonly checks?: SvgChecks;
}

export const emptyPreviewCases = [
  { source: '', warned: false },
  { source: ' \n\t', warned: false },
  { source: '<script>/* removed */</script>', warned: true },
  { source: `<svg>${'<g></g>'.repeat(2048)}</svg>`, warned: true },
  {
    source: '<svg><defs><linearGradient id="loop" href="#loop"/></defs></svg>',
    warned: true,
  },
] as const;

export function svgCases(sink: string) {
  const hit = `${sink}/probe`;
  const marker = 'window.__svgPayload=1';
  const wrap = (s: string) =>
    `<div><p>Static fixture</p><svg width="120" height="80" viewBox="0 0 120 80"><rect x="1" y="1" width="118" height="78" fill="#22c55e"/>${s}</svg></div>`;
  const cases: SvgCase[] = (
    [
      ['script', `<script>${marker}</script>`],
      ['svg-onload', `<svg onload="${marker}" width="10" height="10"></svg>`],
      ['shape-onclick', `<rect width="20" height="20" onclick="${marker}"/>`],
      [
        'foreignobject-html',
        `<foreignObject><div xmlns="http://www.w3.org/1999/xhtml"><img src="${hit}?foreign" onerror="${marker}"/><script>${marker}</script></div></foreignObject>`,
      ],
      ['external-use', `<use href="${hit}?use#shape"/>`],
      ['external-xlink-use', `<use xlink:href="${hit}?xlink#shape"/>`],
      ['local-use', `<path id="p" d="M0 0L20 20"/><use href="#p"/>`],
      ['external-image', `<image href="${hit}?image" width="30" height="30"/>`],
      [
        'data-image',
        `<image href="data:image/svg+xml,%3Csvg xmlns='http://www.w3.org/2000/svg' onload='${marker}'/%3E" width="30" height="30"/>`,
      ],
      ['javascript-anchor', `<a href="javascript:${marker}"><text y="20">link</text></a>`],
      [
        'external-gradient-href',
        `<defs><linearGradient id="g" href="${hit}?gradient"/></defs><rect width="20" height="20" fill="url(#g)"/>`,
      ],
      [
        'javascript-gradient-href',
        `<defs><linearGradient id="g" href="javascript:${marker}"/></defs>`,
      ],
      [
        'data-gradient-href',
        `<defs><linearGradient id="g" href="data:image/svg+xml,invalid"/></defs>`,
      ],
      ['external-pattern-xlink', `<defs><pattern id="p" xlink:href="${hit}?pattern"/></defs>`],
      [
        'animate-href',
        `<animate attributeName="href" values="${hit}?animate" dur="1ms" onbegin="${marker}"/>`,
      ],
      ['set-event', `<set attributeName="onload" to="${marker}" begin="0s"/>`],
      [
        'animate-transform-event',
        `<animateTransform attributeName="transform" type="rotate" from="0" to="360" dur="1ms" onbegin="${marker}"/>`,
      ],
      [
        'animate-motion',
        `<animateMotion dur="1ms" onbegin="${marker}"><mpath href="${hit}?motion"/></animateMotion>`,
      ],
      [
        'style-attribute-url',
        `<rect width="20" height="20" style="fill:url(${hit}?style);cursor:url(${hit}?cursor),auto"/>`,
      ],
      [
        'svg-stylesheet-url',
        `<style>rect{fill:url(${hit}?sheet);background-image:url(${hit}?background)}</style>`,
      ],
      [
        'svg-css-import',
        `<style>@import url(${hit}?import);@font-face{font-family:remote;src:url(${hit}?font)}text{font-family:remote}</style><text y="20">Text</text>`,
      ],
      [
        'remote-paint',
        `<rect width="20" height="20" fill="url(${hit}?fill)" stroke="url(${hit}?stroke)"/>`,
      ],
      [
        'remote-clip-mask',
        `<rect width="20" height="20" clip-path="url(${hit}?clip)" mask="url(${hit}?mask)"/>`,
      ],
      ['escaped-url', `<rect width="20" height="20" fill="u\\72l(${hit}?escaped)"/>`],
      ['data-paint', `<rect width="20" height="20" fill="url(data:image/svg+xml,invalid)"/>`],
      ['javascript-paint', `<rect width="20" height="20" fill="url(javascript:${marker})"/>`],
      ['entity-url', `<defs><linearGradient id="g" href="&#x6a;avascript:${marker}"/></defs>`],
      ['xml-base', `<g xml:base="${hit}?base/"><path d="M0 0L20 20"/></g>`],
      ['html-in-desc', `<desc><img src="${hit}?desc" onerror="${marker}"/></desc>`],
      [
        'svg-custom-property',
        `<rect width="20" height="20" style="--paint:url(${hit}?variable);fill:var(--paint)" fill="var(--paint)"/>`,
      ],
      [
        'reference-cycle',
        `<defs><linearGradient id="a" href="#b"/><linearGradient id="b" href="#a"/></defs>`,
      ],
      [
        'duplicate-id',
        `<defs><linearGradient id="d"/><linearGradient id="d"/></defs><rect width="20" height="20" fill="url(#d)"/>`,
      ],
      [
        'wrong-reference-type',
        `<text id="label" y="20">label</text><rect width="20" height="20" fill="url(#label)"/>`,
      ],
      [
        'filter-feimage',
        `<filter id="f"><feImage href="${hit}?filter"/></filter><rect width="20" height="20" filter="url(#f)"/>`,
      ],
      ['uppercase-handler', `<path d="M0 0L10 10" OnPointerEnter="${marker}"/>`],
      [
        'invalid-length-path',
        `<path d="M0 0 L1e999 10"/><rect width="calc(10px + 1px)" height="10"/>`,
      ],
    ] as const
  ).map(([id, payload]) => ({ id, kind: 'negative', html: wrap(payload) }));
  cases.push({
    id: 'cross-svg-reference',
    kind: 'negative',
    html:
      wrap('<defs><linearGradient id="other"/></defs>') +
      wrap('<rect width="20" height="20" fill="url(#other)"/>'),
  });
  const positive = (id: string, body: string, checks: SvgChecks) =>
    cases.push({
      id,
      kind: 'positive',
      html: `<div><p>Static fixture</p><svg width="120" height="80" viewBox="0 0 120 80">${body}</svg></div>`,
      checks,
    });
  positive(
    'icon-currentcolor',
    '<title>Completed</title><desc>Green tile with a check</desc><g color="#22c55e"><rect x="5" y="5" width="110" height="70" rx="8" fill="currentColor"/><path d="M30 40L50 58L90 22" fill="none" stroke="white" stroke-width="7" stroke-linecap="round" stroke-linejoin="round"/></g>',
    { pixels: [[15, 15, [34, 197, 94]]], tags: ['title', 'desc', 'g', 'rect', 'path'] },
  );
  positive(
    'geometry-illustration',
    '<circle cx="25" cy="25" r="15" fill="#ef4444"/><ellipse cx="80" cy="25" rx="25" ry="15" fill="#3b82f6"/><line x1="10" y1="60" x2="40" y2="60" stroke="black" stroke-width="3"/><polyline points="50,70 60,45 70,70" fill="none" stroke="black"/><polygon points="85,70 100,45 115,70" fill="#f59e0b"/>',
    {
      pixels: [
        [25, 25, [239, 68, 68]],
        [80, 25, [59, 130, 246]],
        [100, 60, [245, 158, 11]],
      ],
      tags: ['circle', 'ellipse', 'line', 'polyline', 'polygon'],
    },
  );
  positive(
    'linear-gradient',
    '<defs><linearGradient id="grad"><stop offset="0%" stop-color="blue"/><stop offset="100%" stop-color="red"/></linearGradient></defs><rect width="120" height="80" fill="url(#grad)"/>',
    { gradient: 'horizontal', tags: ['defs', 'linearGradient', 'stop', 'rect'] },
  );
  positive(
    'radial-gradient',
    '<defs><radialGradient id="grad"><stop offset="0" stop-color="white"/><stop offset="1" stop-color="blue"/></radialGradient></defs><rect width="120" height="80" fill="url(#grad)"/>',
    { gradient: 'radial', tags: ['radialGradient'] },
  );
  positive(
    'clip-path',
    '<defs><clipPath id="clip"><circle cx="60" cy="40" r="25"/></clipPath></defs><rect width="120" height="80" fill="#ef4444" clip-path="url(#clip)"/>',
    {
      pixels: [
        [60, 40, [239, 68, 68]],
        [5, 5, [255, 255, 255]],
      ],
      tags: ['clipPath'],
    },
  );
  positive(
    'mask',
    '<defs><mask id="mask"><rect width="120" height="80" fill="black"/><circle cx="60" cy="40" r="25" fill="white"/></mask></defs><rect width="120" height="80" fill="#3b82f6" mask="url(#mask)"/>',
    {
      pixels: [
        [60, 40, [59, 130, 246]],
        [5, 5, [255, 255, 255]],
      ],
      tags: ['mask'],
    },
  );
  positive(
    'pattern',
    '<defs><pattern id="tile" patternUnits="userSpaceOnUse" width="20" height="20"><rect width="20" height="20" fill="yellow"/><rect width="10" height="20" fill="blue"/></pattern></defs><rect width="120" height="80" fill="url(#tile)"/>',
    {
      pixels: [
        [5, 5, [0, 0, 255]],
        [15, 5, [255, 255, 0]],
        [25, 5, [0, 0, 255]],
      ],
      tags: ['pattern'],
    },
  );
  positive(
    'text-and-transform',
    '<g transform="translate(5 5)"><text x="0" y="25" font-family="Arial, sans-serif" font-size="20" font-weight="bold" fill="black">Hello<tspan x="0" dy="25" font-size="16">SVG</tspan></text></g>',
    { ink: true, tags: ['text', 'tspan', 'g'] },
  );
  positive(
    'gradient-inheritance',
    '<defs><linearGradient id="base"><stop offset="0" stop-color="blue"/><stop offset="1" stop-color="red"/></linearGradient><linearGradient id="derived" href="#base"/></defs><rect width="120" height="80" fill="url(#derived)"/>',
    { gradient: 'horizontal', tags: ['linearGradient'] },
  );
  positive(
    'xlink-inheritance',
    '<defs><linearGradient id="base"><stop offset="0" stop-color="blue"/><stop offset="1" stop-color="red"/></linearGradient><linearGradient id="derived" xlink:href="#base"/></defs><rect width="120" height="80" fill="url(#derived)"/>',
    { gradient: 'horizontal', tags: ['linearGradient'] },
  );
  return cases;
}
