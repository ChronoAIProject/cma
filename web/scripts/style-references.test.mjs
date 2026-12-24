import { describe, expect, it } from 'vitest';
import { styleReferences, utilityOrder } from './style-references.mjs';

const vendor = `
  .react-flow { --xy-ground-default: white; }
  .react-flow__background {
    background: var(--xy-ground, var(--xy-ground-default));
  }
`;

describe('computed-style scope inventory', () => {
  it('requires a fallback at every use of a scoped component property', () => {
    const css = '.box { height: var(--height, var(--token)); width: var(--other, 4px); }';
    expect(styleReferences(css, vendor, ['--height']).body).toEqual(['--other', '--token']);
    expect(
      styleReferences(`${css} .row { min-height: var(--height); }`, vendor, ['--height']).body,
    ).toEqual(['--height', '--other', '--token']);
  });

  it('asks a Tailwind variable for an initial value or a fallback at every use', () => {
    const css = `
      @property --tw-shadow { syntax: '*'; inherits: false; initial-value: 0 0 #0000; }
      @property --tw-ring-inset { syntax: '*'; inherits: false; }
      .a { box-shadow: var(--tw-ring-inset,) 0 0 red, var(--tw-shadow); }
      .b { line-height: var(--tw-leading, 22px); }
    `;
    expect(styleReferences(css, vendor).body).toEqual([]);
    expect(
      styleReferences(`${css} .c { box-shadow: var(--tw-ring-inset) var(--tw-typo); }`, vendor)
        .body,
    ).toEqual(['--tw-ring-inset', '--tw-typo']);
  });

  it('checks vendor fallback chains on Flow and keeps CMA aliases on body', () => {
    expect(
      styleReferences(
        `${vendor}
        .delivery-flow .react-flow { --xy-ground: var(--dsw-alias-bg-layer-2); }
        body { color: var(--ink, black); }`,
        vendor,
      ),
    ).toEqual({
      body: ['--dsw-alias-bg-layer-2', '--ink'],
      flow: ['--xy-ground', '--xy-ground-default'],
    });
  });

  it('does not exempt unknown vendor-looking names or missing CMA aliases', () => {
    expect(
      styleReferences('.react-flow { background: var(--xy-typo, var(--dsw-missing)); }', vendor)
        .body,
    ).toEqual(['--dsw-missing', '--xy-typo']);
  });

  it('retains the body requirement for a vendor name also used outside Flow', () => {
    const css = `${vendor} .other { color: var(--xy-ground); }`;
    expect(styleReferences(css, vendor)).toEqual({
      body: ['--xy-ground'],
      flow: ['--xy-ground-default'],
    });
  });

  it('does not classify mixed selectors or similarly named classes as Flow', () => {
    const css = `
      .react-flow, body { color: var(--xy-ground); }
      .react-flow-imposter { color: var(--xy-ground-default); }
      .react-flow + .other { color: var(--xy-ground); }
    `;
    expect(styleReferences(css, vendor)).toEqual({
      body: ['--xy-ground', '--xy-ground-default'],
      flow: [],
    });
  });

  it('retains references outside declarations in the complete body inventory', () => {
    expect(styleReferences(`${vendor} @supports (color: var(--xy-ground)) {}`, vendor)).toEqual({
      body: ['--xy-ground'],
      flow: ['--xy-ground-default'],
    });
  });
});

describe('order of the built sheets', () => {
  const html =
    '<link rel="icon" href="/i.png"><link rel="stylesheet" href="/assets/index-1.css"><link rel="stylesheet" href="/assets/other-2.css">';
  const utilities = '.w-full{width:100%}.transition-control{transition:none}';
  const page = 'body{--dsw-ink:black}.skeleton{color:var(--dsw-ink)}';

  it('accepts the utilities once, before everything else', () => {
    expect(utilityOrder(html, { 'index-1.css': utilities + page, 'other-2.css': page })).toEqual(
      [],
    );
  });

  it.each([
    ['utilities after other rules', page + utilities, page],
    ['no utilities in the first sheet', page, page],
    ['a second copy', utilities + page, utilities],
    ['a margin without strength', `${utilities}:where(.base\\:mt-2){margin-top:8px}${page}`, page],
  ])('refuses %s', (_, first, other) => {
    expect(utilityOrder(html, { 'index-1.css': first, 'other-2.css': other })).toHaveLength(1);
  });
});
