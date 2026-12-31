// @vitest-environment node

import { readFileSync } from 'node:fs';
import { JSDOM } from 'jsdom';
import { describe, expect, it } from 'vitest';

const html = readFileSync(new URL('../index.html', import.meta.url), 'utf8');

async function openDocument(
  path = '/',
  framed = false,
  onDeadline?: (delay: number) => void,
  assets = '',
) {
  const dom = new JSDOM(html.replace('<head>', '<head>' + assets), {
    url: new URL(path, 'https://example.test'),
    runScripts: 'outside-only',
  });
  const { window } = dom;
  let reveal: (() => void) | undefined;
  if (onDeadline) {
    window.setTimeout = (callback: () => void, delay: number) => {
      reveal = callback;
      onDeadline(delay);
      return 1;
    };
  }
  if (framed) dom.reconfigure({ windowTop: new JSDOM().window });
  const { document } = window;
  const startup = document.querySelector('#cma-startup-script');
  const entry = document.querySelector('script[type="module"][src]');
  const recovery = document.querySelector<HTMLElement>('#cma-startup-recovery');
  if (!startup?.textContent || !entry || !recovery) throw new Error('Startup markup is missing');
  window.eval(startup.textContent);
  await new Promise<void>((resolve) => {
    if (document.readyState === 'loading') {
      document.addEventListener('DOMContentLoaded', () => resolve(), { once: true });
    } else {
      resolve();
    }
  });
  return { document, entry, recovery, reveal, fire: (type: string) => new window.Event(type) };
}

describe('pre-script startup', () => {
  it('keeps the same reveal deadline after the entry loads', async () => {
    const deadlines: number[] = [];
    const { document, entry, reveal, fire } = await openDocument('/', false, (delay) =>
      deadlines.push(delay),
    );
    expect(deadlines).toEqual([200]);
    expect(document.documentElement.dataset.cmaStartup).toBe('waiting');
    entry.dispatchEvent(fire('load'));
    expect(document.documentElement.dataset.cmaStartup).toBe('waiting');
    reveal?.();
    expect(document.documentElement.dataset.cmaStartup).toBe('ready');
    expect(deadlines).toEqual([200]);
  });

  it('includes the brand before React runs and reveals recovery on an entry load error', async () => {
    const { document, entry, recovery, fire } = await openDocument();
    expect(document.documentElement.hasAttribute('data-cma-startup')).toBe(true);
    expect(document.querySelector('#root + #cma-startup .shell-loading__brand img')).not.toBeNull();
    expect(recovery.hidden).toBe(true);

    document.querySelector('.shell-loading__brand img')?.dispatchEvent(fire('error'));
    expect(recovery.hidden).toBe(true);
    entry.dispatchEvent(fire('error'));
    expect(recovery.hidden).toBe(false);
    expect(recovery.querySelector('[role="alert"]')?.textContent).toBe('This page couldn’t open');
    expect(recovery.querySelector('a')?.getAttribute('href')).toBe('/');
  });

  it('shows recovery for the application import after the entry has loaded', async () => {
    const { document, entry, recovery, fire } = await openDocument();
    entry.dispatchEvent(fire('load'));
    entry.dispatchEvent(fire('error'));
    expect(recovery.hidden).toBe(true);
    document.dispatchEvent(fire('cma:application-load-failed'));
    expect(recovery.hidden).toBe(false);
  });

  it.each(['/agent-manager', '/auth/callback', '/?return=1', '/#how'])(
    'preserves the entry on %s',
    async (path) => {
      const { document, entry, recovery, fire } = await openDocument(path);
      entry.dispatchEvent(fire('error'));
      document.dispatchEvent(fire('cma:application-load-failed'));
      expect(document.documentElement.hasAttribute('data-cma-startup')).toBe(false);
      expect(recovery.hidden).toBe(true);
    },
  );

  it('preserves framed home pages', async () => {
    const { document } = await openDocument('/', true);
    expect(document.documentElement.hasAttribute('data-cma-startup')).toBe(false);
  });

  it('starts direct Agent assets before the entry evaluates and matches stylesheet credentials', async () => {
    const assets = `<meta name="cma-agent-route-module" content="/assets/AgentRoutes.js">
      <meta name="cma-agent-route-style" content="/assets/AgentRoutes.css">`;
    const { document } = await openDocument('/agents/agt_open', false, undefined, assets);
    const module = document.querySelector('link[href="/assets/AgentRoutes.js"]');
    expect(module?.getAttribute('rel')).toBe('modulepreload');
    expect(module?.getAttribute('crossorigin')).toBe('anonymous');
    const style = document.querySelector('link[href="/assets/AgentRoutes.css"]');
    expect(style?.getAttribute('rel')).toBe('preload');
    expect(style?.getAttribute('as')).toBe('style');
    expect(style?.getAttribute('crossorigin')).toBe('anonymous');
    for (const path of ['/agents', '/agents/agt_open/details', '/agent-manager']) {
      const { document } = await openDocument(path, false, undefined, assets);
      expect(document.querySelector('link[href="/assets/AgentRoutes.js"]')).toBeNull();
    }
  });
});
