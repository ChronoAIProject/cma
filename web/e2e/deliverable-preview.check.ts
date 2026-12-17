import { readFile } from 'node:fs/promises';
import { expect, test, type Page } from '@playwright/test';
import { notesPath, previewBoundary } from './deliverable-preview-fixtures';

const agentPath = '/agents/agt_contract';
const fileApi = '/api/v1/agents/agt_contract/files';

function filesPanel(page: Page, desktop = false) {
  const computer = page.getByRole('complementary', { name: 'Agent computer' });
  return {
    show: page.getByRole('button', {
      name: desktop ? 'Show Agent computer' : 'Show Agent files',
      exact: true,
    }),
    close: computer.getByRole('button', { name: 'Close computer', exact: true }),
    files: computer.getByRole('tab', { name: 'Files', exact: true }),
    screen: computer.getByRole('tab', { name: 'Screen', exact: true }),
    note: computer.getByRole('button', { name: 'notes.txt', exact: true }),
    editor: computer.getByRole('textbox', { name: 'Contents of notes.txt' }),
    save: computer.getByRole('button', { name: 'Save', exact: true }),
    computer,
  };
}

async function openNotes(page: Page, desktop = false) {
  const panel = filesPanel(page, desktop);
  if (!(await panel.computer.isVisible())) await panel.show.click();
  await panel.files.click();
  await panel.note.click();
  return panel;
}

function fileReceipt(page: Page) {
  return page.waitForResponse(
    (response) => response.request().method() === 'POST' && response.url().endsWith('/files'),
    { timeout: 5000 },
  );
}

async function readStoredNotes(page: Page) {
  return page.evaluate(
    async (url) => {
      const response = await fetch(url);
      if (!response.ok) throw new Error('Independent file read failed.');
      const body: unknown = await response.json();
      if (
        !body ||
        typeof body !== 'object' ||
        !('content_base64' in body) ||
        typeof body.content_base64 !== 'string'
      )
        throw new Error('Independent file read returned no bytes.');
      return atob(body.content_base64);
    },
    `${fileApi}/content?${new URLSearchParams({ path: notesPath })}`,
  );
}

const notices = (page: Page) => page.getByRole('list', { name: 'Current notifications' });

for (const width of [1440, 390]) {
  test.describe(`${width}px`, () => {
    test.use({ viewport: { width, height: 1000 }, hasTouch: width === 390 });
    test('preserves conversation, attachment and pending file save through preview and return focus', async ({
      page,
      baseURL,
    }, info) => {
      const { boundary, control } = await previewBoundary(page, baseURL!);
      await page.addInitScript(
        (mode) => localStorage.setItem('cma:appearance', mode),
        width === 390 ? 'dark' : 'light',
      );
      await page.goto('/agents/agt_contract');
      const composer = page.getByRole('textbox', { name: 'Message', exact: true });
      await composer.fill('Keep this unsent draft');
      const composerNode = await composer.elementHandle();
      const history = page.locator('.agent-surface__conversation');
      const historyNode = await history.elementHandle();
      await page.getByLabel('Choose attachments').setInputFiles({
        name: 'context.txt',
        mimeType: 'text/plain',
        buffer: Buffer.from('Attachment retained'),
      });
      await expect(
        page.getByRole('list', { name: 'Attachments' }).getByText('Ready', { exact: true }),
      ).toBeVisible();
      const computer = page.getByRole('complementary', { name: 'Agent computer' });
      const showComputer = filesPanel(page).show;
      const closeComputer = computer.getByRole('button', { name: 'Close computer', exact: true });
      const files = computer.getByRole('tab', { name: 'Files', exact: true });
      if (!(await computer.isVisible())) await showComputer.click();
      await expect(computer.getByRole('tab', { name: 'Screen', exact: true })).toHaveCount(0);
      await files.click();
      await computer.getByRole('button', { name: 'notes.txt', exact: true }).click();
      const editor = computer.getByRole('textbox', { name: 'Contents of notes.txt' });
      await editor.fill('Pending saved edit');
      const editorNode = await editor.elementHandle();
      await page.getByRole('button', { name: 'Save', exact: true }).click();
      await expect.poll(() => control.saveStarted).toBe(true);
      await closeComputer.click();
      await page.getByText('Verified deliveries.', { exact: true }).scrollIntoViewIfNeeded();
      const card = page.getByRole('button', { name: 'Preview result.txt', exact: true });
      await card.scrollIntoViewIfNeeded();
      await card.focus();
      const top = await history.evaluate((element) => element.scrollTop);
      if (width === 390) await card.tap();
      else await page.keyboard.press('Enter');
      const preview = page.getByRole('complementary', { name: 'Deliverable preview' });
      await expect(preview.getByRole('textbox', { name: 'Contents of result.txt' })).toHaveValue(
        'Verified answer file',
      );
      await expect(preview.getByRole('button', { name: 'Close preview' })).toBeFocused();
      expect(await editorNode!.evaluate((element) => element.isConnected)).toBe(true);
      const column = page.locator('.frame__details');
      await expect
        .poll(async () => (await column.boundingBox())!.width)
        .toBeGreaterThanOrEqual(300);
      expect((await column.boundingBox())!.width).toBeLessThanOrEqual(width);
      const download = preview.getByRole('button', { name: 'Download result.txt' });
      await download.focus();
      const downloaded = page.waitForEvent('download');
      await page.keyboard.press('Enter');
      expect(await readFile((await (await downloaded).path())!, 'utf8')).toBe(
        'Verified answer file',
      );
      await page.screenshot({ path: info.outputPath('preview.png'), fullPage: true });
      const receipt = fileReceipt(page);
      control.releaseSave();
      expect((await receipt).ok()).toBe(true);
      await expect.poll(() => control.saved).toBe(true);
      expect(await readStoredNotes(page)).toBe('Pending saved edit');
      expect(control.saveCount).toBe(1);
      expect(control.saveAborts).toBe(0);
      await expect(
        page.getByRole('list', { name: 'Current notifications' }).getByText('File saved.'),
      ).toHaveCount(1);
      if (width === 390) await preview.getByRole('button', { name: 'Close preview' }).tap();
      else await page.keyboard.press('Escape');
      await expect(preview).not.toBeVisible();
      await expect(card).toBeFocused();
      await expect
        .poll(async () => Math.abs((await history.evaluate((element) => element.scrollTop)) - top))
        .toBeLessThanOrEqual(2);
      expect(
        await composer.evaluate((element, original) => element === original, composerNode),
      ).toBe(true);
      expect(await history.evaluate((element, original) => element === original, historyNode)).toBe(
        true,
      );
      await expect(composer).toHaveValue('Keep this unsent draft');
      await expect(
        page.getByRole('list', { name: 'Attachments' }).getByText('context.txt'),
      ).toBeVisible();
      await expect(
        page.getByRole('list', { name: 'Attachments' }).getByText('Ready', { exact: true }),
      ).toBeVisible();
      await showComputer.click();
      await files.click();
      await expect(editor).toHaveValue('Pending saved edit');
      expect(await editor.evaluate((element, original) => element === original, editorNode)).toBe(
        true,
      );
      await expect(page.getByRole('button', { name: 'Save', exact: true })).toBeDisabled();
      await page.screenshot({ path: info.outputPath('file-save.png'), fullPage: true });
      await closeComputer.click();
      await showComputer.click();
      await expect(computer).toBeVisible();
      await closeComputer.click();
      await expect(composer).toHaveValue('Keep this unsent draft');
      expect(
        await composer.evaluate((element, original) => element === original, composerNode),
      ).toBe(true);
      expect(await history.evaluate((element, original) => element === original, historyNode)).toBe(
        true,
      );
      await expect(
        page.getByRole('list', { name: 'Attachments' }).getByText('context.txt'),
      ).toBeVisible();
      await expect(
        page.getByRole('list', { name: 'Attachments' }).getByText('Ready', { exact: true }),
      ).toBeVisible();
      expect(boundary.errors).toEqual([]);
      expect(boundary.unexpected).toEqual([]);
      expect(boundary.writes).toEqual([]);
    });

    for (const committed of [false, true]) {
      test(`acknowledges a save after Close computer with commit before response=${committed}`, async ({
        page,
        baseURL,
      }) => {
        const { control } = await previewBoundary(page, baseURL!);
        control.commitBeforeResponse = committed;
        await page.goto(agentPath);
        const panel = await openNotes(page);
        await panel.editor.fill('Confirmed after close');
        await panel.save.click();
        await expect.poll(() => control.saveCount).toBe(1);
        expect(await readStoredNotes(page)).toBe(
          committed ? 'Confirmed after close' : 'Original notes',
        );
        await panel.close.click();
        const receipt = fileReceipt(page);
        control.releaseSave();
        expect((await receipt).ok()).toBe(true);
        expect(await readStoredNotes(page)).toBe('Confirmed after close');
        await expect(notices(page).getByText('File saved.')).toHaveCount(1);
        await panel.show.click();
        await panel.files.click();
        await expect(panel.editor).toHaveValue('Confirmed after close');
        await expect(panel.save).toBeDisabled();
        await panel.editor.fill('Second intentional edit');
        await panel.save.click();
        await expect.poll(() => control.saveCount).toBe(2);
        const secondReceipt = fileReceipt(page);
        control.releaseSave();
        expect((await secondReceipt).ok()).toBe(true);
        expect(await readStoredNotes(page)).toBe('Second intentional edit');
        expect(control.saveAborts).toBe(0);
      });
    }

    test('isolates unsafe samples, renders a raster, falls back for PDF and clears revoked content', async ({
      page,
      baseURL,
    }, info) => {
      const { boundary, control } = await previewBoundary(page, baseURL!);
      await page.goto('/agents/agt_contract');
      if (await page.getByRole('button', { name: 'Back to conversation', exact: true }).isVisible())
        await page.getByRole('button', { name: 'Back to conversation', exact: true }).click();
      const preview = page.getByRole('complementary', { name: 'Deliverable preview' });
      await page.getByText('Verified deliveries.', { exact: true }).scrollIntoViewIfNeeded();
      for (const name of ['report.md', 'unsafe.html', 'unsafe.svg', 'report.pdf', 'pixel.png']) {
        const card = page.getByRole('button', { name: `Preview ${name}`, exact: true });
        if (width === 390) await card.tap();
        else await card.click();
        await expect(preview.getByText('Loading preview…')).not.toBeVisible();
        if (name === 'report.md')
          await expect(preview.getByRole('heading', { name: 'Safe report' })).toBeVisible();
        if (name === 'unsafe.html' || name === 'unsafe.svg')
          await expect(preview.getByRole('textbox')).toHaveValue(/window.previewExecuted/);
        if (name === 'report.pdf')
          await expect(
            preview.getByText('Preview is not supported; download to view this file.'),
          ).toBeVisible();
        if (name === 'pixel.png') {
          const image = preview.getByRole('img', { name: 'pixel.png' });
          await expect(image).toBeVisible();
          expect(await image.evaluate((element: HTMLImageElement) => element.naturalWidth)).toBe(1);
        }
        expect(await preview.locator('script, iframe, object, embed, a[href]').count()).toBe(0);
        const content = preview.getByRole('region', { name: 'Preview content', exact: true });
        await expect(content.locator('svg')).toHaveCount(name === 'pixel.png' ? 1 : 0);
        if (name === 'pixel.png') {
          await expect(
            preview.getByRole('button', { name: 'Open full-screen image' }).locator('svg'),
          ).toHaveCount(1);
        }
        expect(await page.evaluate(() => Object.hasOwn(window, 'previewExecuted'))).toBe(false);
        await page.screenshot({ path: info.outputPath(name + '.png'), fullPage: true });
        await preview.getByRole('button', { name: 'Close preview' }).click();
        await expect(card).toBeFocused();
      }
      await page.getByRole('button', { name: 'Preview result.txt', exact: true }).click();
      await expect(preview.getByRole('textbox')).toHaveValue('Verified answer file');
      control.revoked = true;
      await page.evaluate(() => window.dispatchEvent(new Event('focus')));
      await expect(preview).toHaveCount(0);
      await expect(page.getByRole('textbox', { name: 'Contents of result.txt' })).toHaveCount(0);
      await expect(preview.getByRole('button', { name: 'Download result.txt' })).toHaveCount(0);
      await page.screenshot({ path: info.outputPath('revoked.png'), fullPage: true });
      expect(boundary.errors).toEqual([]);
      expect(boundary.unexpected).toEqual([]);
    });
  });
}

for (const committed of [false, true]) {
  test(`acknowledges a save on Home with commit before response=${committed}`, async ({
    page,
    baseURL,
  }) => {
    const { control } = await previewBoundary(page, baseURL!);
    control.commitBeforeResponse = committed;
    await page.goto(agentPath);
    const panel = await openNotes(page);
    await panel.editor.fill('Confirmed on Home');
    await panel.save.click();
    await expect.poll(() => control.saveCount).toBe(1);
    await page.getByRole('link', { name: 'CMA home', exact: true }).click();
    const leave = page.getByRole('dialog', { name: 'Leave before confirming the save?' });
    await expect(leave).toBeVisible();
    await leave.getByRole('button', { name: 'Leave anyway', exact: true }).click();
    await expect(page).toHaveURL(new URL('/agent-manager', baseURL).href);
    await expect(leave).toBeHidden();
    const receipt = fileReceipt(page);
    control.releaseSave();
    expect((await receipt).ok()).toBe(true);
    await expect(notices(page).getByText('File saved.')).toHaveCount(1);
    expect(await readStoredNotes(page)).toBe('Confirmed on Home');
    await page.locator(`a[href="${agentPath}"]`).click();
    await openNotes(page);
    await expect(panel.editor).toHaveValue('Confirmed on Home');
    await expect(panel.save).toBeDisabled();
    expect(control.saveCount).toBe(1);
    expect(control.saveAborts).toBe(0);
  });
}

test('keeps the saved editor across Screen and a compact layout after closing', async ({
  page,
  baseURL,
}) => {
  const { boundary, control } = await previewBoundary(page, baseURL!);
  boundary.agent = { ...boundary.agent, desktop: true };
  await page.setViewportSize({ width: 1440, height: 1000 });
  await page.goto(agentPath);
  const panel = await openNotes(page, true);
  await panel.editor.fill('Confirmed through layout change');
  const original = await panel.editor.elementHandle();
  await panel.save.click();
  await expect.poll(() => control.saveCount).toBe(1);
  await panel.close.click();
  await panel.show.click();
  await panel.screen.click();
  await page.setViewportSize({ width: 390, height: 1000 });
  await panel.files.click();
  expect(await panel.editor.evaluate((element, node) => element === node, original)).toBe(true);
  const receipt = fileReceipt(page);
  control.releaseSave();
  expect((await receipt).ok()).toBe(true);
  await expect(panel.save).toBeDisabled();
  expect(await readStoredNotes(page)).toBe('Confirmed through layout change');
  expect(control.saveAborts).toBe(0);
});

for (const width of [1440, 390]) {
  for (const theme of ['light', 'dark']) {
    test(`Markdown deliverable keeps its extension and one scrollable surface at ${width}px in ${theme}`, async ({
      page,
      baseURL,
    }, info) => {
      const name =
        '中文项目交付说明和实施计划以及跨团队审核验收和后续工作记录附录范围风险与维护指南.md';
      const heading = '项目交付说明';
      const code = 'const reviewSummary = ' + 'reviewStep'.repeat(35) + ';';
      const inline = '0123456789abcdef'.repeat(5);
      const link = 'https://example.invalid/' + 'review-notes'.repeat(15);
      const table = [
        Array.from({ length: 16 }, (_, index) => `Column ${index + 1}`),
        Array(16).fill('---'),
        Array(16).fill('Review complete'),
      ]
        .map((cells) => `| ${cells.join(' | ')} |`)
        .join('\n');
      const body = Buffer.from(
        `# ${heading}\n\n## 实施计划\n\n长代码示例 \`${inline}\`\n\n` +
          `\`\`\`js\n${code}\n\`\`\`\n\n[${link}](${link})\n\n${table}\n\n` +
          '请核对交付范围及后续工作。\n\n'.repeat(65) +
          '## 审核结束\n',
      );
      await page.setViewportSize({ width, height: width === 1440 ? 900 : 844 });
      await page.addInitScript((mode) => localStorage.setItem('cma:appearance', mode), theme);
      await page.emulateMedia({ reducedMotion: 'reduce' });
      const { boundary } = await previewBoundary(page, baseURL!, [[name, body]], {
        kind: 'document',
        id: `doc_${'c'.repeat(32)}`,
        revision: 1,
      });
      await page.goto(agentPath);
      await page.getByText('Verified deliveries.', { exact: true }).scrollIntoViewIfNeeded();
      const opener = page.getByRole('button', { name: `Preview ${name}`, exact: true });
      await expect(opener).toBeVisible();
      await opener.focus();
      await opener.press('Enter');
      const preview = page.getByRole('complementary', { name: 'Deliverable preview' });
      const title = preview.getByRole('heading', { name, exact: true });
      const content = preview.getByRole('heading', { name: heading, exact: true });
      const download = preview.getByRole('button', { name: `Download ${name}`, exact: true });
      const close = preview.getByRole('button', { name: 'Close preview', exact: true });
      await expect(content).toBeVisible();
      await expect(close).toBeFocused();
      await page.evaluate(() => document.fonts.ready.then(() => undefined));
      const top = (await content.boundingBox())!.y - (await preview.boundingBox())!.y;
      const geometry = await preview.evaluate((panel) => {
        const header = panel.firstElementChild;
        const body = header?.nextElementSibling;
        if (!header || !body) throw new Error('Preview layout is missing');
        const start = body.querySelector('h2');
        if (!start?.parentElement) throw new Error('Document heading is missing');
        return {
          headerHeight: header.getBoundingClientRect().height,
          textStartY: start.parentElement.getBoundingClientRect().top,
          headingY: start.getBoundingClientRect().top,
          previewOverflow: panel.scrollWidth - panel.clientWidth,
          bodyOverflow: body.scrollWidth - body.clientWidth,
          pageOverflow: document.documentElement.scrollWidth - document.documentElement.clientWidth,
        };
      });
      await info.attach('preview geometry', {
        body: JSON.stringify({ width, theme, top, ...geometry }),
        contentType: 'application/json',
      });
      const captures = process.env.CMA_MARKDOWN_PREVIEW_CAPTURES;
      if (captures)
        await page.screenshot({
          path: `${captures}/${width}-${theme}.png`,
          animations: 'disabled',
        });

      const focusRing = await close.evaluate((button) => {
        const bounds = button.getBoundingClientRect();
        const style = window.getComputedStyle(button);
        const outset =
          Number.parseFloat(style.outlineWidth) + Number.parseFloat(style.outlineOffset);
        return { style: style.outlineStyle, top: bounds.top - outset };
      });
      expect(focusRing.style).toBe('solid');
      expect(focusRing.top).toBeGreaterThanOrEqual(0);
      await expect(title).toHaveAttribute('title', name);
      const header = preview.locator('header').filter({
        has: page.getByRole('heading', { name, exact: true }),
      });
      await expect(header.getByText('Document revision 1')).toBeVisible();
      await expect(header.getByText('.md', { exact: true })).toBeInViewport();
      await expect(
        header.getByRole('button', { name: `Download ${name}`, exact: true }),
      ).toBeVisible();
      await expect(
        header.getByRole('button', { name: 'Close preview', exact: true }),
      ).toBeVisible();
      await expect(preview.getByText('Ready to download', { exact: true })).toHaveCount(0);
      expect(top).toBeLessThan(100);
      expect(geometry).toMatchObject({ previewOverflow: 0, bodyOverflow: 0, pageOverflow: 0 });
      expect(geometry.headerHeight).toBeLessThanOrEqual(49);
      for (const text of [inline, link]) {
        const rendered = preview.getByText(text, { exact: true });
        expect(
          await rendered.evaluate((element) => element.getClientRects().length),
        ).toBeGreaterThan(1);
      }
      await expect(preview.getByRole('link')).toHaveCount(0);
      const block = preview.locator('pre').filter({ hasText: code });
      await expect(block).toBeVisible();
      expect(await block.evaluate((element) => element.scrollWidth > element.clientWidth)).toBe(
        true,
      );
      await preview.getByRole('button', { name: 'Copy code' }).focus();
      await page.keyboard.press('Tab');
      await expect(block).toBeFocused();
      await page.keyboard.press('ArrowRight');
      await expect.poll(() => block.evaluate((element) => element.scrollLeft)).toBeGreaterThan(0);
      const tableScroll = preview.getByRole('table').locator('..');
      expect(
        await tableScroll.evaluate((element) => element.scrollWidth > element.clientWidth),
      ).toBe(true);
      await tableScroll.focus();
      await expect(tableScroll).toBeFocused();
      await page.keyboard.press('ArrowRight');
      await expect
        .poll(() => tableScroll.evaluate((element) => element.scrollLeft))
        .toBeGreaterThan(0);
      await expect(preview.getByRole('heading', { name: '审核结束' })).not.toBeInViewport();
      await preview.getByRole('heading', { name: '审核结束' }).scrollIntoViewIfNeeded();
      await expect(preview.getByRole('heading', { name: '审核结束' })).toBeInViewport();
      await expect(close).toBeInViewport();

      const downloaded = page.waitForEvent('download');
      await download.click();
      const file = await downloaded;
      expect(file.suggestedFilename()).toBe(name);
      expect(await readFile((await file.path())!)).toEqual(body);
      await page.keyboard.press('Escape');
      await expect(preview).not.toBeVisible();
      await expect(opener).toBeFocused();
      expect(boundary.unexpected).toEqual([]);
    });
  }
}
