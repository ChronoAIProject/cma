import { expect, it } from 'vitest';

const diagrams = import.meta.glob<string>('../../../api/crates/cmaeg/assets/docs/*.svg', {
  eager: true,
  query: '?raw',
  import: 'default',
});

const titles: Record<string, string> = {
  'architecture-0': 'Ownership and topology',
  'architecture-1': 'Console',
  'protocol-0': '0. Service flows at a glance',
  'protocol-1': 'Flow A — Create, inspect and test a channel',
  'protocol-2': 'Flow B — Telegram message to agent reply',
  'protocol-3': 'Flow C — Custom event ingress and response modes',
  'protocol-4': 'Flow D — Deliver results and interpret receipts',
  'protocol-5': 'Flow E — Use the agent tools',
  'protocol-6': 'Flow F — Implement a downstream agent provider',
  'protocol-7': 'Flow G — Update policy, rotate credentials and delete',
  'protocol-8': 'Flow H — Replica restart and recovery boundaries',
  'protocol-9': 'Interactive Telegram flow',
};

it('imports all 12 canonical gateway diagrams', () => {
  expect(Object.keys(diagrams).sort()).toEqual(
    Object.keys(titles)
      .map((name) => `../../../api/crates/cmaeg/assets/docs/${name}.svg`)
      .sort(),
  );
});

it.each(Object.entries(diagrams))(
  'names the standalone SVG document and graphic: %s',
  (path, source) => {
    const document = new DOMParser().parseFromString(source, 'image/svg+xml');
    expect(document.querySelector('parsererror')).toBeNull();
    const svg = document.documentElement;
    expect(svg.localName).toBe('svg');
    expect(svg.namespaceURI).toBe('http://www.w3.org/2000/svg');

    const rootTitles = [...svg.children].filter((child) => child.localName === 'title');
    expect(rootTitles).toHaveLength(1);
    const title = rootTitles[0]!;
    expect(title.namespaceURI).toBe(svg.namespaceURI);
    expect(title.id.trim()).not.toBe('');
    expect(title.textContent?.trim()).toBe(titles[path.split('/').at(-1)!.replace('.svg', '')]);
    expect(title.textContent?.trim()).not.toBe('');
    expect(svg.getAttribute('aria-labelledby')).toBe(title.id);
    expect(document.getElementById(title.id)).toBe(title);
  },
);
