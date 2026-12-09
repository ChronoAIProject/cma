import { createHash } from 'node:crypto';
import { readFile } from 'node:fs/promises';
import { expect, test, type Page } from '@playwright/test';
import { previewBoundary, samples } from './deliverable-preview-fixtures';

const shell = '**/html-preview-renderer.html';
const title = 'Static HTML preview of ';
const notice =
  'Static preview · Scripts and external links are disabled. Download the original file for full interactivity.';
const csp =
  "default-src 'none'; script-src 'self'; style-src 'self'; img-src 'self' data:; font-src 'self'; connect-src 'self'; frame-src 'self'; object-src 'none'; base-uri 'none'; form-action 'self'";
const pixel = `data:image/png;base64,${samples[5][1].toString('base64')}`;
const source = `<!doctype html><style>@import url(/preview-probe/import); h1 { color: rgb(12, 34, 56); background-image:url(/preview-probe/css); }</style>
<h1 onclick="window.pageHandlerRan = true">Static report</h1>
<p style="color: rgb(65, 43, 21); background-image:url(${pixel})">Report content</p>
<a href="/preview-probe/link" ping="/preview-probe/ping" target="_blank">External link</a>
<img src="${pixel}" alt="Embedded pixel"><img src="/preview-probe/image"><meta http-equiv="refresh" content="0;url=/preview-probe/meta">
<form action="/preview-probe/form"><button>Submit</button></form>
<script>window.pageScriptRan = true</script>`;

async function setup(page: Page, baseURL: string) {
  const fixture = await previewBoundary(page, baseURL);
  await page.route(
    (url) => url.pathname === '/agents/agt_contract',
    async (route) =>
      route.fulfill({
        response: await route.fetch(),
        headers: { 'content-security-policy': csp, 'content-type': 'text/html; charset=utf-8' },
      }),
  );
  return fixture;
}

async function openDelivery(page: Page, name = 'unsafe.html') {
  const back = page.getByRole('button', { name: 'Back to conversation' });
  if (await back.isVisible()) await back.click();
  await page.getByText('Verified deliveries.', { exact: true }).scrollIntoViewIfNeeded();
  const card = page.getByRole('button', { name: `Preview ${name}`, exact: true });
  await card.click();
  return card;
}

for (const [theme, width] of [
  ['light', 1600],
  ['light', 390],
  ['dark', 1600],
  ['dark', 390],
] as const) {
  test.describe(`${theme} ${width}px`, () => {
    test.use({ viewport: { width, height: 900 }, colorScheme: theme });
    test('deliverables render in the opaque shell and restore focus', async ({ page, baseURL }) => {
      const { control } = await setup(page, baseURL!);
      await page.goto('/agents/agt_contract');
      const card = await openDelivery(page);
      const preview = page.getByRole('complementary', { name: 'Deliverable preview' });
      const frame = page.frameLocator(`iframe[title="${title}unsafe.html"]`);
      await expect(frame.getByText('same origin link')).toBeVisible();
      await expect(frame.locator('a[href], svg, form')).toHaveCount(0);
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
      await frame.locator('body').press('Escape');
      await expect(preview.getByRole('button', { name: 'Expand preview' })).toBeFocused();
      await frame.locator('body').press('Escape');
      await expect(iframe).toHaveCount(0);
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
      const { control } = await setup(page, baseURL!);
      const bytes = Buffer.from(source);
      const entry = {
        path: 'sample.HTML',
        name: 'sample.HTML',
        kind: 'file',
        size_bytes: bytes.length,
        hidden: false,
      };
      await page.route('**/api/v1/agents/agt_contract/files/tree**', (route) => {
        const path = new URL(route.request().url()).searchParams.get('path') ?? '';
        return route.fulfill({
          json: {
            path,
            entries: [{ ...entry, path: path ? path + '/' + entry.name : entry.name }],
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
      await computer.getByRole('button', { name: entry.name, exact: true }).click();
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
      await preview.getByRole('tab', { name: 'Code' }).click();
      await expect(iframe).toHaveCount(0);
      const editor = preview.getByRole('textbox');
      const draft = '<h1>Uncommitted preview</h1>';
      await editor.fill(draft);
      await preview.getByRole('tab', { name: 'Preview' }).click();
      await expect(frame.getByRole('heading', { name: 'Uncommitted preview' })).toBeVisible();
      const download = page.waitForEvent('download');
      await preview.getByRole('button', { name: 'Download sample.HTML' }).click();
      expect(await readFile((await (await download).path())!)).toEqual(bytes);
      await preview.getByRole('tab', { name: 'Code' }).click();
      await expect(editor).toHaveValue(draft);
      await expect(preview.getByRole('button', { name: 'Reload file' })).toBeEnabled();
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
    });
  });
}

test('hash mismatch fails closed and keeps the source available', async ({ page, baseURL }) => {
  await setup(page, baseURL!);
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
