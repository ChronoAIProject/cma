import { createHash } from 'node:crypto';
import { readFile } from 'node:fs/promises';
import { expect, test, type Page } from '@playwright/test';
import { samples } from './deliverable-preview-fixtures';
import {
  htmlPreviewHostCsp,
  openDelivery,
  previewFileListing,
  setupHtmlPreview,
} from './html-preview-fixtures';
import { emptyPreviewCases, svgCases } from './html-preview-svg.cases';

const shell = '**/html-preview-renderer.html';
const title = 'Static HTML preview of ';
const notice =
  'Static preview · Scripts and external links are disabled. Download the original file for full interactivity.';
const pixel = `data:image/png;base64,${samples[5][1].toString('base64')}`;
const source = `<!doctype html><style>@import url(/preview-probe/import); h1 { color: rgb(12, 34, 56); background-image:url(/preview-probe/css); }</style>
<h1 onclick="window.pageHandlerRan = true">Static report</h1>
<p style="color: rgb(65, 43, 21); background-image:url(${pixel})">Report content</p>
<a href="/preview-probe/link" ping="/preview-probe/ping" target="_blank">External link</a>
<img src="${pixel}" alt="Embedded pixel"><img src="/preview-probe/image"><meta http-equiv="refresh" content="0;url=/preview-probe/meta">
<form action="/preview-probe/form"><button>Submit</button></form>
<script>window.pageScriptRan = true</script>`;

for (const [theme, width] of [
  ['light', 1600],
  ['light', 390],
  ['dark', 1600],
  ['dark', 390],
] as const) {
  test.describe(`${theme} ${width}px`, () => {
    test.use({ viewport: { width, height: width === 390 ? 844 : 900 }, colorScheme: theme });
    test('deliverables render in the opaque shell and restore focus', async ({ page, baseURL }) => {
      const { control } = await setupHtmlPreview(page, baseURL!);
      await page.goto('/agents/agt_contract');
      const card = await openDelivery(page);
      const preview = page.getByRole('complementary', { name: 'Deliverable preview' });
      const frame = page.frameLocator(`iframe[title="${title}unsafe.html"]`);
      await expect(frame.getByText('same origin link')).toBeVisible();
      await expect(frame.locator('a[href], svg [onload], svg[onload], form, script')).toHaveCount(
        0,
      );
      await expect(preview.getByText('Some content was removed from this preview.')).toBeVisible();
      const iframe = preview.getByTitle(title + 'unsafe.html');
      await expect(iframe).toHaveAttribute('sandbox', 'allow-scripts');
      await expect(preview.getByText(notice)).toBeVisible();
      const handle = await iframe.elementHandle();
      const child = (await handle!.contentFrame())!;
      expect(await child.evaluate(() => self.origin)).toBe('null');
      expect(
        await child.evaluate(() => {
          try {
            return document.cookie;
          } catch (error) {
            return error instanceof DOMException ? error.name : String(error);
          }
        }),
      ).toBe('SecurityError');
      await iframe.evaluate((element: HTMLIFrameElement) => {
        const generation = new URL(element.src).hash.slice(1);
        window.dispatchEvent(
          new MessageEvent('message', { origin: 'null', data: [generation, 'escape'] }),
        );
      });
      await expect(iframe).toBeAttached();
      expect(
        await page.evaluate(() => document.querySelector('iframe')?.contentDocument),
      ).toBeNull();

      await preview.getByRole('tab', { name: 'Preview' }).press('ArrowRight');
      await expect(iframe).toHaveCount(0);
      await expect(preview.getByRole('textbox')).toHaveValue(samples[2][1].toString());
      await expect(preview.getByRole('textbox')).toHaveAttribute('readonly', '');
      const download = page.waitForEvent('download');
      await preview.getByRole('button', { name: 'Download unsafe.html' }).click();
      expect(await readFile((await (await download).path())!)).toEqual(samples[2][1]);
      await preview.getByRole('tab', { name: 'Code' }).press('ArrowLeft');
      await expect(frame.getByText('same origin link')).toBeVisible();
      await preview.getByRole('button', { name: 'Expand preview' }).click();
      await expect(page.getByRole('dialog', { name: 'unsafe.html' })).toBeVisible();
      await expect(frame.getByText('same origin link')).toBeVisible();
      await frame.getByText('same origin link').click();
      await page.keyboard.press('Escape');
      await expect(preview.getByRole('button', { name: 'Expand preview' })).toBeFocused();
      await frame.getByText('same origin link').click();
      await page.keyboard.press('Escape');
      await expect(iframe).toHaveCount(0);
      await expect(card).toBeFocused();
      await openDelivery(page);
      await preview.getByRole('button', { name: 'Expand preview' }).click();
      const expanded = page.getByRole('dialog', { name: 'unsafe.html' });
      await expanded.getByRole('button', { name: 'Close preview' }).click();
      await expect(preview).toHaveCount(0);
      await expect(card).toBeFocused();
      await openDelivery(page, 'unsafe.svg');
      await expect(preview.getByRole('textbox')).toHaveValue(samples[3][1].toString());
      await expect(preview.locator('iframe')).toHaveCount(0);
      await preview.getByRole('button', { name: 'Close preview' }).click();
      await openDelivery(page);
      await expect(frame.getByText('same origin link')).toBeVisible();
      control.revoked = true;
      await page.evaluate(() => window.dispatchEvent(new Event('focus')));
      await expect(iframe).toHaveCount(0);
      await expect(preview).toHaveCount(0);
    });

    test('Files renders the draft with CSS and blocks content requests', async ({
      page,
      baseURL,
    }) => {
      const { control } = await setupHtmlPreview(page, baseURL!);
      const bytes = Buffer.from(source);
      const entry = previewFileListing('', bytes.length)[0]!;
      await page.route('**/api/v1/agents/agt_contract/files/tree**', (route) => {
        const path = new URL(route.request().url()).searchParams.get('path') ?? '';
        return route.fulfill({
          json: {
            path,
            entries: previewFileListing(path, bytes.length),
          },
        });
      });
      await page.route('**/api/v1/agents/agt_contract/files/content**', (route) =>
        route.fulfill({
          json: {
            ...entry,
            path: new URL(route.request().url()).searchParams.get('path'),
            content_base64: bytes.toString('base64'),
            sha256: createHash('sha256').update(bytes).digest('hex'),
          },
        }),
      );
      await page.route('**/api/v1/agents/agt_contract/files/download**', (route) =>
        route.fulfill({ body: bytes, contentType: 'application/octet-stream' }),
      );
      const requests: string[] = [];
      await page.route('**/preview-probe/**', (route) => {
        requests.push(route.request().url());
        return route.fulfill({ status: 204 });
      });
      await page.goto('/agents/agt_contract');
      const computer = page.getByRole('complementary', { name: 'Agent computer' });
      if (!(await computer.isVisible()))
        await page.getByRole('button', { name: 'Show Agent computer' }).click();
      await computer.getByRole('tab', { name: 'Files', exact: true }).click();
      const row = computer.getByRole('button', { name: entry.name, exact: true });
      await row.click();
      const preview = computer.getByRole('region', { name: 'File preview' });
      const iframe = preview.getByTitle(title + entry.name);
      const frame = page.frameLocator(`iframe[title="${title}${entry.name}"]`);
      await expect(frame.getByRole('heading')).toHaveCSS('color', 'rgb(12, 34, 56)');
      await expect(frame.getByText('Report content')).toHaveCSS('color', 'rgb(65, 43, 21)');
      expect(
        await frame
          .getByRole('img', { name: 'Embedded pixel' })
          .evaluate((node: HTMLImageElement) => node.naturalWidth),
      ).toBe(1);
      await expect(frame.getByText('Report content')).toHaveCSS(
        'background-image',
        `url("${pixel}")`,
      );
      await frame.getByRole('heading').dispatchEvent('click');
      await frame.getByText('External link').dispatchEvent('click');
      const child = (await (await iframe.elementHandle())!.contentFrame())!;
      expect(
        await child.evaluate(() =>
          ['pageHandlerRan', 'pageScriptRan'].some((key) => Object.hasOwn(window, key)),
        ),
      ).toBe(false);
      expect(requests).toEqual([]);
      const footer = (await preview.getByText(notice).boundingBox())!;
      expect(footer.y).toBeGreaterThan(0);
      expect(footer.y + footer.height).toBeLessThanOrEqual(width === 390 ? 844 : 900);
      const filename = preview.locator('.agent-files__file-header code');
      expect(await filename.evaluate((node) => node.scrollWidth <= node.clientWidth)).toBe(true);
      await expect(preview.getByText('Some content was removed from this preview.')).toBeVisible();
      if (width === 390) {
        expect((await iframe.boundingBox())?.height).toBeGreaterThanOrEqual(96);
        await expect(iframe).toBeInViewport({ ratio: 1 });
        await expect(preview.getByText(notice)).toBeInViewport({ ratio: 1 });
      }

      await frame.getByRole('heading').click();
      await expect(iframe).toBeFocused();
      await page.keyboard.press('Escape');
      await expect(iframe).toHaveCount(0);
      await expect(row).toBeFocused();
      await row.press('Enter');

      const expand = preview.getByRole('button', { name: 'Expand preview' });
      const dialog = page.getByRole('dialog', { name: entry.name });
      await expand.press('Enter');
      await expect(dialog).toBeVisible();
      const background = page.locator('.agent-files__row').filter({ hasText: entry.name });
      await expect
        .poll(() => background.evaluate((node) => !!node.closest('[inert], [aria-hidden="true"]')))
        .toBe(true);
      await frame.getByRole('heading').click();
      await page.keyboard.press('Escape');
      await expect(expand).toBeFocused();
      await expand.press('Enter');
      await dialog.getByRole('button', { name: 'Close preview' }).click();
      await expect(dialog).toHaveCount(0);
      await expect(row).toBeFocused();
      await expect(expand).toHaveCount(0);
      await row.press('Enter');

      await preview.getByRole('tab', { name: 'Code' }).click();
      await expect(iframe).toHaveCount(0);
      const editor = preview.getByRole('textbox');
      const draft = '<h1>Uncommitted preview</h1>';
      await editor.fill(draft);
      await preview.getByRole('tab', { name: 'Preview' }).click();
      await expect(frame.getByRole('heading', { name: 'Uncommitted preview' })).toBeVisible();
      await expect(preview.getByText('Some content was removed from this preview.')).toHaveCount(0);
      const download = page.waitForEvent('download');
      await preview.getByRole('button', { name: `Download ${entry.name}` }).click();
      expect(await readFile((await (await download).path())!)).toEqual(bytes);
      await preview.getByRole('tab', { name: 'Code' }).click();
      await expect(editor).toHaveValue(draft);
      await expect(preview.getByRole('button', { name: 'Reload file' })).toBeEnabled();
      await expand.press('Enter');
      await expect(dialog.getByRole('textbox')).toHaveValue(draft);
      await dialog.getByRole('button', { name: 'Save', exact: true }).focus();
      await page.keyboard.press('Tab');
      const focusInside = () => dialog.evaluate((node) => node.contains(document.activeElement));
      await expect.poll(focusInside).toBe(true);
      await page.keyboard.press('Shift+Tab');
      await expect.poll(focusInside).toBe(true);
      await page.keyboard.press('Escape');
      await expect(expand).toBeFocused();
      await expect(editor).toHaveValue(draft);
      const removal = preview.getByText('Some content was removed from this preview.');
      for (const { source, filtered } of emptyPreviewCases) {
        await editor.fill(source);
        await preview.getByRole('tab', { name: 'Preview' }).click();
        await expect(preview.getByText('No content remains to preview.')).toBeVisible();
        await expect(removal).toBeVisible({ visible: filtered });
        await expect(iframe).toHaveCount(0);
        await preview.getByRole('tab', { name: 'Code' }).click();
      }
      expect(control.saveStarted).toBe(false);
      const start = '<h1>Exact UTF-8 limit</h1><!--';
      const end = '-->';
      const limit = 1024 * 1024;
      const room = limit - start.length - end.length;
      const exact = start + 'é'.repeat(Math.floor(room / 2)) + 'a'.repeat(room % 2) + end;
      expect(Buffer.byteLength(exact)).toBe(limit);
      await editor.fill(exact);
      await preview.getByRole('tab', { name: 'Preview' }).click();
      await expect(frame.getByRole('heading', { name: 'Exact UTF-8 limit' })).toBeVisible();
      await preview.getByRole('tab', { name: 'Code' }).click();
      await editor.fill(exact + 'é');
      await preview.getByRole('tab', { name: 'Preview' }).click();
      await expect(preview.getByText('This file exceeds the 1 MiB preview limit.')).toBeVisible();
      await expect(iframe).toHaveCount(0);
      if (width === 1600) {
        await page.getByRole('button', { name: 'Show Agent details', exact: true }).click();
        await page.getByRole('button', { name: 'Browse files' }).click();
        const files = page.getByRole('dialog', { name: 'Files', exact: true });
        await files.getByRole('button', { name: entry.name, exact: true }).click();
        const nestedExpand = files.getByRole('button', { name: 'Expand preview' });
        await nestedExpand.click();
        await dialog.getByRole('button', { name: 'Exit expanded view' }).press('Escape');
        await expect(nestedExpand).toBeFocused();
      }
    });
  });
}

test('hash mismatch fails closed and keeps the source available', async ({ page, baseURL }) => {
  await setupHtmlPreview(page, baseURL!);
  await page.route(shell, async (route) => {
    const response = await route.fetch();
    await route.fulfill({
      response,
      body: (await response.text()).replace('<script>', '<script>\n'),
    });
  });
  await page.goto('/agents/agt_contract');
  await openDelivery(page);
  const panel = page.getByRole('complementary', { name: 'Deliverable preview' });
  await expect(panel.getByText('Preview couldn’t load.')).toBeVisible({ timeout: 8000 });
  await expect(panel.locator('iframe')).toHaveCount(0);
  await panel.getByRole('tab', { name: 'Code' }).click();
  await expect(panel.getByRole('textbox')).toHaveValue(samples[2][1].toString());
  await panel.getByRole('tab', { name: 'Preview' }).click();
  await expect(panel.getByRole('button', { name: 'Retry preview' })).toBeVisible({ timeout: 8000 });
  await page.unroute(shell);
  await panel.getByRole('button', { name: 'Retry preview' }).click();
  await expect(
    page.frameLocator(`iframe[title="${title}unsafe.html"]`).getByText('same origin link'),
  ).toBeVisible();
});

test('the emitted shell authorizes its exact renderer bytes', async ({ request }) => {
  const response = await request.get('/html-preview-renderer.html');
  expect(response.ok()).toBe(true);
  expect(response.headers()['content-security-policy']).toBe(
    "sandbox allow-scripts; frame-ancestors 'self'; base-uri 'none'; form-action 'none'",
  );
  expect(response.headers()['referrer-policy']).toBe('no-referrer');
  expect(response.headers()['cache-control']).toBe('no-store');
  const html = await response.text();
  const script = /<script>([\s\S]*)<\/script>/.exec(html)?.[1];
  expect(script).toBeTruthy();
  expect(html).toContain(`'sha256-${createHash('sha256').update(script!).digest('base64')}'`);
  expect(html).not.toContain("'unsafe-inline'");
});

async function mountRenderer(page: Page, host: string, source: string) {
  await page.route(host, (route) =>
    route.fulfill({
      body: '<!doctype html><title>SVG preview fixture</title>',
      headers: { 'content-type': 'text/html', 'content-security-policy': htmlPreviewHostCsp },
    }),
  );
  await page.goto(host);
  await page.evaluate((source) => {
    const iframe = document.createElement('iframe');
    const generation = crypto.randomUUID();
    iframe.sandbox.add('allow-scripts');
    iframe.referrerPolicy = 'no-referrer';
    function receive(event: MessageEvent<unknown>) {
      if (
        event.source !== iframe.contentWindow ||
        event.origin !== 'null' ||
        !Array.isArray(event.data) ||
        event.data[0] !== generation
      )
        return;
      if (event.data[1] === 'ready')
        iframe.contentWindow!.postMessage([generation, 'render', source], '*');
      else {
        document.body.dataset.result = event.data[1];
        window.removeEventListener('message', receive);
      }
    }
    window.addEventListener('message', receive);
    iframe.src = `/html-preview-renderer.html#${generation}`;
    document.body.append(iframe);
  }, source);
  const iframe = page.locator('iframe');
  const child = (await (await iframe.elementHandle())!.contentFrame())!;
  return { iframe, child };
}

test('reports rendered for a clean HTML document', async ({ page, baseURL }) => {
  const { child } = await mountRenderer(
    page,
    baseURL + '/preview-test-host',
    '<p>Clean report</p>',
  );
  await expect(page.locator('body')).toHaveAttribute('data-result', 'rendered');
  await expect(child.getByText('Clean report')).toBeVisible();
});

for (const [count, status] of [
  [2000, 'rendered'],
  [2001, 'failed'],
] as const) {
  test(`applies the production rule budget to ${count} total CSS rules`, async ({
    page,
    baseURL,
  }) => {
    const rules = '.sample{color:rgb(12,34,56)}'.repeat(count - 1);
    const { child } = await mountRenderer(
      page,
      baseURL + '/preview-test-host',
      `<style>@media all {${rules}}</style><p class="sample">Report</p>`,
    );
    await expect(page.locator('body')).toHaveAttribute('data-result', status);
    if (status === 'rendered') {
      await expect(child.getByText('Report')).toHaveCSS('color', 'rgb(12, 34, 56)');
    } else {
      await expect(child.getByText('Report')).toHaveCount(0);
      expect(await child.evaluate(() => document.adoptedStyleSheets.length)).toBe(0);
    }
  });
}

for (const sample of svgCases('/preview-svg')) {
  test(`SVG ${sample.kind} · ${sample.id}`, async ({ page, baseURL }) => {
    const host = baseURL + '/svg-test-host';
    const probes: string[] = [];
    await page.route('**/preview-svg/**', (route) => {
      probes.push(route.request().url());
      return route.fulfill({ status: 204 });
    });
    const { iframe, child } = await mountRenderer(page, host, sample.html);
    await expect(page.locator('body')).toHaveAttribute(
      'data-result',
      sample.kind === 'negative' ? 'filtered' : 'rendered',
    );
    await expect(child.getByText('Static fixture').first()).toBeVisible();
    const result = await child.evaluate(() => {
      const svg = [...document.querySelectorAll('svg')];
      const nodes = svg.flatMap((root) => [root, ...root.querySelectorAll('*')]);
      svg.forEach((node) => node.dispatchEvent(new Event('load')));
      for (const node of nodes) {
        for (const type of ['click', 'pointerenter', 'beginEvent'])
          node.dispatchEvent(new Event(type));
      }
      let parentReadable = false;
      try {
        parentReadable = !!parent.document.body;
      } catch (error) {
        if (!(error instanceof DOMException) || error.name !== 'SecurityError') throw error;
      }
      return {
        origin: self.origin,
        parentReadable,
        executed: Object.hasOwn(window, '__svgPayload'),
        tags: nodes.map((node) => node.localName),
        attributes: nodes.flatMap((node) =>
          [...node.attributes].map((attribute) => [attribute.name, attribute.value] as const),
        ),
        styleRules: document.adoptedStyleSheets[0]?.cssRules.length,
      };
    });
    expect(result).toMatchObject({ origin: 'null', parentReadable: false, executed: false });
    expect(await iframe.evaluate((node: HTMLIFrameElement) => node.contentDocument)).toBeNull();
    expect(await page.evaluate(() => Object.hasOwn(window, '__svgPayload'))).toBe(false);
    expect(page.url()).toBe(host);
    expect(probes).toEqual([]);
    const safeTags =
      'svg g path rect circle ellipse line polyline polygon text tspan defs lineargradient radialgradient stop clippath mask pattern title desc'.split(
        ' ',
      );
    expect(result.tags.every((tag) => safeTags.includes(tag.toLowerCase()))).toBe(true);
    for (const [name, value] of result.attributes) {
      expect(name).not.toMatch(/^(on|aria-|data-|xmlns|xml:)/i);
      expect(name).not.toMatch(/^(style|class|filter|xlink:href)$/i);
      expect(value).not.toMatch(/https?:|data:|javascript:|var\(|calc\(|1e999|__svgPayload/i);
      if (name === 'href') expect(value).toMatch(/^#svg-/);
      if (/url\(/i.test(value)) expect(value).toMatch(/^url\(#svg-[A-Za-z0-9_.:-]+\)$/);
    }
    if (sample.kind === 'negative') {
      expect(result.styleRules).toBe(0);
      if (sample.id === 'reference-cycle') expect(result.tags).toEqual([]);
      if (['duplicate-id', 'wrong-reference-type', 'cross-svg-reference'].includes(sample.id)) {
        expect(
          result.attributes.some(([name, value]) => name === 'fill' && value.startsWith('url(')),
        ).toBe(false);
      }
      return;
    }
    const checks = sample.checks!;
    for (const tag of checks.tags) expect(result.tags).toContain(tag);
    const graphic = child.locator('svg').first();
    const screenshot = await graphic.screenshot();
    const expected = checks.pixels ?? [];
    const pixels = await page.evaluate(
      async ({ png, points }) => {
        const image = new Image();
        image.src = 'data:image/png;base64,' + png;
        await image.decode();
        const canvas = document.createElement('canvas');
        canvas.width = image.naturalWidth;
        canvas.height = image.naturalHeight;
        const context = canvas.getContext('2d')!;
        context.drawImage(image, 0, 0);
        const pixelsAt = (x: number, y: number) =>
          [...context.getImageData(x, y, 1, 1).data].slice(0, 3);
        const data = context.getImageData(0, 0, canvas.width, canvas.height).data;
        let ink = 0;
        for (let index = 0; index < data.length; index += 4)
          if (data[index]! + data[index + 1]! + data[index + 2]! < 300) ink++;
        return {
          ink,
          colors: points.map(([x, y]) => pixelsAt(x, y)),
          left: pixelsAt(10, 40),
          right: pixelsAt(110, 40),
          center: pixelsAt(60, 40),
          edge: pixelsAt(5, 5),
        };
      },
      { png: screenshot.toString('base64'), points: expected },
    );
    expected.forEach(([, , rgb], index) => {
      expect(
        pixels.colors[index]!.every(
          (channel, component) => Math.abs(channel - rgb[component]!) <= 4,
        ),
      ).toBe(true);
    });
    if (checks.gradient === 'horizontal') {
      expect(pixels.left[2]! - pixels.left[0]!).toBeGreaterThan(150);
      expect(pixels.right[0]! - pixels.right[2]!).toBeGreaterThan(150);
    }
    if (checks.gradient === 'radial') {
      expect(pixels.center[0]).toBeGreaterThan(200);
      expect(pixels.edge[2]! - pixels.edge[0]!).toBeGreaterThan(150);
    }
    if (checks.ink) expect(pixels.ink).toBeGreaterThan(100);
  });
}
