import { readFile } from 'node:fs/promises';
import { expect, test, type Page } from '@playwright/test';
import { previewBoundary } from './deliverable-preview-fixtures';
import { heldResponse } from './fe-auth-reads.fixture';

const deliveryPath = '**/api/v1/agents/agt_contract/answers/**/download*';
const name = '团队贡献集的可行性与组织方案及交付审核说明.md';
const documentHeading = '项目交付说明';
const markdown = Buffer.from(
  '# ' +
    documentHeading +
    '\n\n' +
    '## 实施计划\n\n' +
    '记录编号 `' +
    '0123456789abcdef'.repeat(5) +
    '`\n\n' +
    '```js\nconst ids = "' +
    'reviewStep'.repeat(22) +
    '";\n```\n\n' +
    Array.from(
      { length: 25 },
      (_, index) => `### 第 ${index + 1} 节\n\n这里是要保留的阅读位置。`,
    ).join('\n\n'),
);

async function openMarkdown(page: Page, baseURL: string) {
  const { boundary } = await previewBoundary(page, baseURL, [[name, markdown]], {
    kind: 'document',
    id: `doc_${'c'.repeat(32)}`,
    revision: 1,
  });
  await page.goto('/agents/agt_contract');
  const draft = page.getByRole('textbox', { name: 'Message', exact: true });
  await draft.fill('Keep this unsent draft');
  await page.getByText('Verified deliveries.', { exact: true }).scrollIntoViewIfNeeded();
  const opener = page.getByRole('button', { name: `Preview ${name}`, exact: true });
  await expect(opener).toBeVisible();
  await opener.focus();
  const openerBox = await opener.boundingBox();
  await opener.press('Enter');
  const preview = page.getByRole('complementary', { name: 'Deliverable preview' });
  const heading = preview.getByRole('heading', { name: documentHeading });
  await expect(heading).toBeVisible();
  return {
    boundary,
    close: preview.getByRole('button', { name: 'Close preview', exact: true }),
    download: preview.getByRole('button', { name: `Download ${name}`, exact: true }),
    heading,
    preview,
    body: preview.getByRole('region', { name: 'Preview content', exact: true }),
    opener,
    openerBox,
    draft,
  };
}

for (const { width, height } of [
  { width: 1440, height: 900 },
  { width: 390, height: 844 },
  { width: 320, height: 568 },
]) {
  for (const theme of ['light', 'dark'] as const) {
    test.describe(`${width}px in ${theme}`, () => {
      test.use({ viewport: { width, height }, hasTouch: width < 500, isMobile: width < 500 });
      test('keeps the Markdown reading position and focus through download retry', async ({
        page,
        baseURL,
      }, info) => {
        await page.addInitScript((value) => localStorage.setItem('cma:appearance', value), theme);
        await page.emulateMedia({ reducedMotion: 'reduce' });
        const { boundary, close, download, heading, preview, body, opener, openerBox, draft } =
          await openMarkdown(page, baseURL!);
        await page.evaluate(() => document.fonts.ready.then(() => undefined));
        const captureFolder = process.env.CMA_MARKDOWN_PREVIEW_CAPTURES;
        const capture = async (state: string) => {
          if (captureFolder) {
            await page.screenshot({
              path: `${captureFolder}/${width}-${theme}-${state}.png`,
              animations: 'disabled',
            });
          }
        };
        await expect(close).toBeFocused();
        await capture('reading');
        const focus = await close.evaluate((button) => {
          const bounds = button.getBoundingClientRect();
          const style = getComputedStyle(button);
          return {
            height: bounds.height,
            top: bounds.top - parseFloat(style.outlineWidth) - parseFloat(style.outlineOffset),
          };
        });

        const scrollTop = 820;
        await body.evaluate((area, top) => {
          area.scrollTop = top;
        }, scrollTop);
        await download.focus();
        const revision = preview.getByText('Document revision 1', { exact: true });
        const title = preview.getByRole('heading', { name, exact: true });
        const header = preview.locator('header');
        const geometry = await Promise.all([
          header.boundingBox(),
          title.boundingBox(),
          download.boundingBox(),
          close.boundingBox(),
        ]);
        await capture('scrolled');

        const releaseRetry = heldResponse();
        let attempts = 0;
        await page.route(deliveryPath, async (route) => {
          attempts++;
          if (attempts === 1) {
            return route.fulfill({ status: 503, json: { code: 'deliverable_unavailable' } });
          }
          await releaseRetry.ready;
          return route.fallback();
        });
        try {
          await download.press('Enter');
          const failed = preview.getByText('Download failed', { exact: true });
          await expect(
            failed.or(preview.getByText('Download unavailable. Try downloading again.')),
          ).toBeVisible();
          await capture('failed');
          await expect(failed).toBeVisible();
          await expect(revision).toBeHidden();
          const retry = preview.getByRole('button', { name: 'Retry download', exact: true });
          await expect(retry).toBeFocused();
          await expect(heading).toBeAttached();
          expect(await body.evaluate((area) => area.scrollTop)).toBe(scrollTop);
          expect(
            await Promise.all([
              header.boundingBox(),
              title.boundingBox(),
              retry.boundingBox(),
              close.boundingBox(),
            ]),
          ).toEqual(geometry);
          expect(focus.top).toBeGreaterThanOrEqual(0);
          if (width < 500) expect(focus.height).toBe(44);

          await retry.press('Enter');
          await expect.poll(() => attempts).toBe(2);
          await expect(retry).toHaveAttribute('aria-busy', 'true');
          await expect(retry).toBeFocused();
          await page.keyboard.press('Enter');
          const saving = page.waitForEvent('download');
          releaseRetry.release();
          const saved = await saving;
          expect(saved.suggestedFilename()).toBe(name);
          expect(await readFile((await saved.path())!)).toEqual(markdown);
          await expect(revision).toBeVisible();
          await expect(download).toBeFocused();
          expect(attempts).toBe(2);
          expect(await body.evaluate((area) => area.scrollTop)).toBe(scrollTop);
          await capture('recovered');
        } finally {
          releaseRetry.release();
        }

        await info.attach('preview metrics', {
          body: JSON.stringify({ width, theme, focus, scrollTop, attempts, geometry }),
          contentType: 'application/json',
        });
        await page.keyboard.press('Escape');
        await expect(preview).toHaveCount(0);
        await expect(opener).toBeFocused();
        expect(await opener.boundingBox()).toEqual(openerBox);
        await expect(draft).toHaveValue('Keep this unsent draft');
        expect(boundary.unexpected).toEqual([]);
      });
    });
  }
}

test('retries the download of a Markdown file one byte above the preview limit', async ({
  page,
  baseURL,
}) => {
  const filename = 'large-report.md';
  const bytes = Buffer.alloc(1_048_577, 'a');
  const { control } = await previewBoundary(page, baseURL!, [[filename, bytes]]);
  await page.goto('/agents/agt_contract');
  await page.getByText('Verified deliveries.', { exact: true }).scrollIntoViewIfNeeded();
  await page.getByRole('button', { name: `Preview ${filename}`, exact: true }).click();
  const preview = page.getByRole('complementary', { name: 'Deliverable preview' });
  const download = preview.getByRole('button', { name: `Download ${filename}`, exact: true });
  const previewLimit = preview.getByText(
    'Preview exceeds the 1 MiB limit. Download to view this file.',
  );
  await expect(previewLimit).toBeVisible();
  expect(control.requests.filter((path) => path.endsWith('/download'))).toHaveLength(0);
  await page.route(
    deliveryPath,
    (route) => route.fulfill({ status: 503, json: { code: 'deliverable_unavailable' } }),
    { times: 1 },
  );

  await download.click();
  await expect(preview.getByText('Download unavailable. Try downloading again.')).toBeVisible();
  await expect(download).toBeEnabled();
  await expect(download).toBeFocused();
  const downloaded = page.waitForEvent('download');
  await download.press('Enter');
  const file = await downloaded;
  expect(file.suggestedFilename()).toBe(filename);
  expect(await readFile((await file.path())!)).toEqual(bytes);
  await expect(previewLimit).toBeVisible();
  expect(control.requests.filter((path) => path.endsWith('/download'))).toHaveLength(1);
});

for (const outcome of [
  { code: 'resource_forbidden', status: 403 },
  { code: 'deliverable_changed', status: 409 },
  { code: 'invalid_bytes', status: 200 },
]) {
  test(`clears the Markdown when a download retry returns ${outcome.code}`, async ({
    page,
    baseURL,
  }) => {
    const { download, preview, heading } = await openMarkdown(page, baseURL!);
    await page.route(
      deliveryPath,
      (route) => route.fulfill({ status: 503, json: { code: 'deliverable_unavailable' } }),
      { times: 1 },
    );
    await download.click();
    const retry = preview.getByRole('button', { name: 'Retry download', exact: true });
    await expect(retry).toBeEnabled();
    await page.route(deliveryPath, (route) =>
      outcome.status === 200
        ? route.fulfill({
            contentType: 'application/octet-stream',
            body: Buffer.alloc(markdown.length, 'x'),
          })
        : route.fulfill({
            status: outcome.status,
            json: { code: outcome.code, detail: 'The selected delivery is unavailable.' },
          }),
    );
    let saved = 0;
    page.on('download', () => {
      saved++;
    });
    await retry.press('Enter');
    if (outcome.status === 403) {
      await expect(preview).toHaveCount(0);
    } else {
      await expect(
        preview.getByText(
          outcome.status === 409 ? 'File changed since this answer' : 'Preview failed; retry.',
        ),
      ).toBeVisible();
      await expect(download).toBeDisabled();
    }
    await expect(heading).toHaveCount(0);
    await expect(retry).toHaveCount(0);
    expect(saved).toBe(0);
  });
}
