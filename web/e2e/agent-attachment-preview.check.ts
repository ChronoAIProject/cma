import { createHash } from 'node:crypto';
import { readFile } from 'node:fs/promises';
import { expect, test, type Locator } from '@playwright/test';
import { attachmentMarker, splitAttachmentMessage } from '../src/agent/attachments';
import { binding, LocalAgentV2 } from './agent-v2.fixture';

const agent = 'agt_contract';
const filename = '截图.png';
const storedName = '__.png';
const attachmentId = `att_${'a'.repeat(64)}`;
const path = `attachments/${agent}/${attachmentId}/${storedName}`;
const png = Buffer.from(
  'iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mP8/x8AAwMCAO+aD1sAAAAASUVORK5CYII=',
  'base64',
);

test('LOCAL sends a paper attachment to an existing Agent with its exact path and metadata', async ({
  page,
  baseURL,
}) => {
  const fixture = new LocalAgentV2();
  const name = 'synthetic-paper.pdf';
  const mediaType = 'application/pdf';
  const encoded = await readFile(
    new URL('./fixtures/synthetic-paper.pdf.base64', import.meta.url),
    'utf8',
  );
  const bytes = Buffer.from(encoded, 'base64');
  const digest = '2641c07f967d8872c26a86b29968e828573fcd3a170f63149087502432426ffa';
  const storedPath = `/home/attachments/${agent}/${attachmentId}/${name}`;
  let uploads = 0;

  try {
    await fixture.route(page, baseURL!);
    await page.route(`**/api/v1/agents/${agent}/attachments?*`, async (route) => {
      const request = route.request();
      expect(request.method()).toBe('POST');
      expect(new URL(request.url()).searchParams.get('name')).toBe(name);
      expect(request.headers()['content-type']).toBe(mediaType);
      expect(request.headers()['idempotency-key']).toBeTruthy();
      const body = request.postDataBuffer() ?? Buffer.alloc(0);
      expect(body).toEqual(bytes);
      expect(createHash('sha256').update(body).digest('hex')).toBe(digest);
      uploads++;
      await route.fulfill({
        status: 201,
        json: {
          id: attachmentId,
          agent_id: agent,
          name,
          path: storedPath,
          size_bytes: bytes.length,
          media_type: mediaType,
          sha256: digest,
        },
      });
    });

    await page.goto(`/agents/${agent}`);
    const input = page.getByRole('textbox', { name: 'Message', exact: true });
    await input.fill('Read the attached paper and its appendix.');
    await page.getByLabel('Choose attachments', { exact: true }).setInputFiles({
      name,
      mimeType: mediaType,
      buffer: bytes,
    });
    const draft = page.getByRole('list', { name: 'Attachments', exact: true });
    await expect(draft).toContainText('Ready');
    await expect(draft.getByText(name, { exact: true })).toBeVisible();
    expect(fixture.writes).toEqual([]);

    await page.getByRole('button', { name: 'Send message', exact: true }).click();
    await expect.poll(() => fixture.writes.length).toBe(1);
    const sent = fixture.writes[0]?.body.input;
    if (typeof sent !== 'string') throw new Error('Missing the sent attachment message');
    expect(splitAttachmentMessage(sent)).toEqual({
      text: 'Read the attached paper and its appendix.',
      files: [{ name, path: storedPath, size_bytes: bytes.length, media_type: mediaType }],
    });
    expect(uploads).toBe(1);
    expect(fixture.errors).toEqual([]);
    expect(fixture.boundary.unexpected).toEqual([]);
  } finally {
    await fixture.close(page);
  }
});

async function loaded(image: Locator) {
  await expect(image).toBeVisible();
  await expect
    .poll(() => image.evaluate((element: HTMLImageElement) => element.naturalWidth))
    .toBe(1);
}

for (const width of [390, 1600]) {
  for (const colorScheme of ['light', 'dark'] as const) {
    test(`LOCAL restores and previews sent attachments at ${width}px in ${colorScheme}`, async ({
      page,
      baseURL,
    }) => {
      const fixture = new LocalAgentV2();
      let uploads = 0;
      let reads = 0;
      let unavailable = false;
      await page.setViewportSize({ width, height: 900 });
      await page.emulateMedia({ colorScheme });
      const theme = () =>
        page.evaluate(
          (dark) => document.body.toggleAttribute('data-ds-dark-theme', dark),
          colorScheme === 'dark',
        );
      try {
        await fixture.route(page, baseURL!);
        await page.route(`**/api/v1/agents/${agent}/attachments?*`, (route) => {
          uploads++;
          expect(route.request().method()).toBe('POST');
          expect(new URL(route.request().url()).searchParams.get('name')).toBe(filename);
          return route.fulfill({
            status: 201,
            json: {
              id: attachmentId,
              agent_id: agent,
              name: storedName,
              path: `/home/${path}`,
              size_bytes: png.length,
              media_type: 'image/png',
              sha256: createHash('sha256').update(png).digest('hex'),
            },
          });
        });
        await page.route(`**/api/v1/agents/${agent}/files/download?*`, (route) => {
          reads++;
          expect(route.request().method()).toBe('GET');
          expect(new URL(route.request().url()).searchParams.get('path')).toBe(path);
          return unavailable
            ? route.fulfill({ status: 404, json: { code: 'resource_not_found' } })
            : route.fulfill({ body: png, contentType: 'application/octet-stream' });
        });
        await page.goto(`/agents/${agent}`);
        await theme();
        const field = page.getByRole('textbox', { name: 'Message', exact: true });
        await field.fill('Review this screenshot');
        await field.evaluate(
          (element, { bytes, name }) => {
            const clipboardData = new DataTransfer();
            clipboardData.items.add(new File([new Uint8Array(bytes)], name, { type: 'image/png' }));
            element.dispatchEvent(
              new ClipboardEvent('paste', { bubbles: true, clipboardData, cancelable: true }),
            );
          },
          { bytes: [...png], name: filename },
        );
        const draft = page.getByRole('list', { name: 'Attachments', exact: true });
        await expect(draft).toContainText('Ready');
        await loaded(draft.locator('img'));
        await expect(
          draft.getByRole('button', { name: `Remove ${filename}`, exact: true }),
        ).toBeVisible();
        await expect(draft.getByText(filename, { exact: true })).toBeVisible();
        await page.reload();
        await theme();
        await expect(draft.getByText(filename, { exact: true })).toBeVisible();
        await expect(draft).toContainText('Ready');
        await loaded(draft.locator('img'));
        expect(uploads).toBe(1);
        expect(reads).toBe(1);

        await page.getByRole('button', { name: 'Send message', exact: true }).click();
        await expect.poll(() => fixture.writes.length).toBe(1);
        const content = fixture.writes[0]!.body.input;
        expect(content).toContain(`/home/${path}`);
        fixture.append({ type: 'turn_started', turn_sequence: 1 }, binding);
        fixture.append({ type: 'message', role: 'user', content });
        fixture.append({ type: 'turn_completed', turn_sequence: 1 });
        const preview = page.getByRole('button', { name: `Preview ${filename}`, exact: true });
        const dialog = page.getByRole('dialog', { name: filename });
        await expect(draft).toHaveCount(0);
        await preview.click();
        await loaded(dialog.getByRole('img', { name: filename }));
        await page.keyboard.press('Escape');
        await expect(dialog).not.toBeVisible();

        const snapshots = fixture.snapshots;
        await page.reload();
        await theme();
        await expect.poll(() => fixture.snapshots).toBeGreaterThan(snapshots);
        await preview.click();
        await loaded(dialog.getByRole('img', { name: filename }));
        await page.keyboard.press('Escape');
        await expect(dialog).not.toBeVisible();

        unavailable = true;
        await preview.click();
        await expect(dialog.getByText('Image preview unavailable.')).toBeVisible();
        await expect(dialog).toHaveAccessibleName(filename);
        expect(uploads).toBe(1);
        expect(reads).toBe(4);
        expect(fixture.errors).toEqual([]);
        expect(fixture.boundary.unexpected).toEqual([]);
      } finally {
        await fixture.close(page);
      }
    });
  }
}

for (const unavailable of [false, true]) {
  test(`LOCAL keeps keyboard focus through ${unavailable ? 'failed' : 'loaded'} attachment previews`, async ({
    page,
    baseURL,
  }) => {
    const fixture = new LocalAgentV2();
    let release!: () => void;
    const result = new Promise<void>((resolve) => {
      release = resolve;
    });
    const files = [
      { name: filename, path: `/home/${path}`, size_bytes: png.length, media_type: 'image/png' },
    ];
    fixture.append({ type: 'turn_started', turn_sequence: 1 }, binding);
    fixture.append({
      type: 'message',
      role: 'user',
      content: `Review this screenshot${attachmentMarker}${JSON.stringify(files)}`,
    });
    fixture.append({ type: 'turn_completed', turn_sequence: 1 });
    try {
      await fixture.route(page, baseURL!);
      await page.route(`**/api/v1/agents/${agent}/files/download?*`, async (route) => {
        await result;
        return unavailable
          ? route.fulfill({ status: 404, json: { code: 'resource_not_found' } })
          : route.fulfill({ body: png, contentType: 'application/octet-stream' });
      });
      await page.goto(`/agents/${agent}`);
      const opener = page.getByRole('button', { name: `Preview ${filename}`, exact: true });
      const dialog = page.getByRole('dialog', { name: filename });
      await opener.focus();
      await page.keyboard.press('Enter');
      const loadingClose = dialog.getByRole('button', { name: 'Close', exact: true });
      await expect(dialog.getByText('Loading image preview…')).toBeVisible();
      await expect(loadingClose).toBeFocused();
      await page.keyboard.press('Tab');
      await expect(loadingClose).toBeFocused();
      await page.keyboard.press('Shift+Tab');
      await expect(loadingClose).toBeFocused();

      release();
      if (unavailable) await expect(dialog.getByText('Image preview unavailable.')).toBeVisible();
      else await loaded(dialog.getByRole('img', { name: filename }));
      await expect(dialog.locator(':focus')).toHaveCount(1);
      for (const key of ['Tab', 'Shift+Tab']) {
        for (let step = 0; step < 8; step++) {
          await page.keyboard.press(key);
          await expect(dialog.locator(':focus')).toHaveCount(1);
        }
      }

      await page.keyboard.press('Escape');
      await expect(dialog).not.toBeVisible();
      await expect(opener).toBeFocused();
      expect(fixture.errors).toEqual([]);
      expect(fixture.boundary.unexpected).toEqual([]);
    } finally {
      release();
      await fixture.close(page);
    }
  });
}
