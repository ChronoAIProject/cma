import { expect, test, type Page } from '@playwright/test';
import { documentCapacityAppearance } from './documents-capacity.fixture';
import { documentId, LocalDocuments } from './documents.fixture';

const list = '**/api/v1/documents';
const detail = `${list}/${documentId}`;
type Write = { key: string | undefined; body: Record<string, unknown> };

function hold() {
  let release!: () => void;
  const untilReleased = new Promise<void>((resolve) => {
    release = resolve;
  });
  return { release, untilReleased };
}

async function create(page: Page, title: string) {
  await page.getByRole('button', { name: 'New document', exact: true }).press('Enter');
  const dialog = page.getByRole('dialog', { name: 'New document' });
  await dialog.getByRole('textbox', { name: 'Title' }).fill(title);
  await dialog.getByRole('button', { name: 'Create document', exact: true }).press('Enter');
  return dialog;
}

for (const width of [390, 1600]) {
  for (const theme of ['light', 'dark'] as const) {
    test(`LOCAL deleting releases the last slot for only one competing request at ${width}px in ${theme}`, async ({
      page,
      context,
      baseURL,
    }) => {
      const other = await context.newPage();
      const fixture = new LocalDocuments();
      const replacement = `doc_${'d'.repeat(32)}`;
      let charged = true;
      let deleted = false;
      const firstWrite = hold();
      const attempts: Write[] = [];
      const committed: Write[] = [];
      for (const tab of [page, other]) {
        await documentCapacityAppearance(tab, width, theme);
        await fixture.route(tab, baseURL!);
        await tab.route(`${list}/quota**`, async (route) => {
          const id = new URL(route.request().url()).searchParams.get('deleted_document_id');
          await route.fulfill({
            json: {
              state: 'ready',
              deletion_available: true,
              max_document_bytes: 1024,
              document_count: { used: Number(charged), limit: 1 },
              retained_objects: { used: Number(charged), limit: 1 },
              retained_bytes: { used: charged ? 100 : 0, limit: 1024 },
              reclaim_state: id === documentId && deleted ? 'released' : undefined,
            },
          });
        });
        await tab.route(list, async (route) => {
          const request = route.request();
          if (request.method() !== 'POST') return route.fallback();
          const write: Write = {
            key: request.headers()['idempotency-key'],
            body: request.postDataJSON() as Write['body'],
          };
          attempts.push(write);
          if (attempts.length === 1) await firstWrite.untilReleased;
          if (charged) {
            await route.fulfill({
              status: 429,
              contentType: 'application/problem+json',
              json: {
                code: 'document_capacity',
                detail: 'Document capacity reached',
                limit_reasons: ['document_count', 'retained_objects'],
              },
            });
          } else {
            charged = true;
            committed.push(write);
            fixture.document.id = replacement;
            await route.fallback();
          }
        });
      }
      await page.route(detail, async (route) => {
        if (route.request().method() === 'DELETE') {
          deleted = true;
          charged = false;
        }
        await route.fallback();
      });
      await page.goto('/artifacts');
      await expect(page.locator('body[data-ds-dark-theme]')).toHaveCount(theme === 'dark' ? 1 : 0);
      await expect(page.getByText(/Document slots: 1 of 1/)).toBeVisible();
      await page.getByRole('button', { name: 'Delete Product brief' }).press('Enter');
      const deletion = page.getByRole('dialog', { name: 'Delete document?' });
      await deletion.getByRole('button', { name: 'Delete document', exact: true }).press('Enter');
      await expect(page.getByText('Quota for the deleted document was released.')).toBeVisible();
      await expect(page.getByText(/Document slots: 0 of 1/)).toBeVisible();
      await expect(page.getByRole('searchbox', { name: 'Search artifacts' })).toBeFocused();
      await other.goto('/artifacts');
      await expect(other.getByText(/Document slots: 0 of 1/)).toBeVisible();

      const losingDialog = await create(page, 'Draft to retain');
      try {
        await expect.poll(() => attempts.length).toBe(1);
        await create(other, 'Last slot');
        await expect(other).toHaveURL(`/artifacts/${replacement}`);
      } finally {
        firstWrite.release();
      }
      await expect(
        losingDialog.getByRole('alert').filter({ hasText: 'Limits reached:' }),
      ).toContainText('Limits reached: document count, stored document versions and objects.');
      await expect(losingDialog.getByRole('textbox', { name: 'Title' })).toHaveValue(
        'Draft to retain',
      );
      await expect(losingDialog.getByRole('button', { name: 'Retry creation' })).toBeFocused();
      expect(attempts).toHaveLength(2);
      expect(attempts[0]?.key).toBeTruthy();
      expect(attempts[1]?.key).toBeTruthy();
      expect(attempts[0]?.key).not.toBe(attempts[1]?.key);
      expect(committed).toEqual([attempts[1]]);
      expect(fixture.writes.map((write) => write.method)).toEqual(['DELETE', 'POST']);
      expect(fixture.boundary.unexpected).toEqual([]);
      expect(fixture.boundary.errors).toEqual([]);
    });

    test(`LOCAL timed-out save replays its committed snapshot with keyboard focus at ${width}px in ${theme}`, async ({
      page,
      baseURL,
    }) => {
      await documentCapacityAppearance(page, width, theme);
      const fixture = new LocalDocuments();
      await fixture.route(page, baseURL!);
      const ready = hold();
      const attempts: Write[] = [];
      const initialRevision = fixture.document.revision;
      await page.route(detail, async (route) => {
        const request = route.request();
        if (request.method() !== 'PATCH') return route.fallback();
        const write: Write = {
          key: request.headers()['idempotency-key'],
          body: request.postDataJSON() as Write['body'],
        };
        if (attempts.push(write) === 1) {
          fixture.document.revision++;
          fixture.document.source_revision = fixture.document.revision;
          fixture.document.title = String(write.body.title);
          fixture.markdown = String(write.body.markdown);
          await route.fulfill({ status: 408, json: { detail: 'Request timed out' } });
        } else {
          await ready.untilReleased;
          expect(write).toEqual(attempts[0]);
          await route.fulfill({ json: fixture.document });
        }
      });
      await page.goto(`/artifacts/${documentId}`);
      await expect(page.locator('body[data-ds-dark-theme]')).toHaveCount(theme === 'dark' ? 1 : 0);
      const title = page.getByRole('textbox', { name: 'Document title' });
      await title.fill('Submitted title');
      await page.getByRole('button', { name: 'Save', exact: true }).press('Enter');
      await expect(
        page.getByRole('alert').filter({ hasText: 'We can’t confirm your last save' }),
      ).toBeVisible();
      await title.fill('Newer local draft');
      const retry = page.getByRole('button', { name: 'Retry same save' });
      try {
        await retry.press('Enter');
        await expect(retry).toBeFocused();
        await expect(retry).toBeDisabled();
        await page.keyboard.press('Enter');
      } finally {
        ready.release();
      }
      await expect(retry).toHaveCount(0);
      await expect(title).toBeFocused();
      await expect(title).toHaveValue('Newer local draft');
      await expect(page.getByRole('status').filter({ hasText: 'Unsaved changes' })).toBeVisible();
      expect(attempts).toHaveLength(2);
      expect(attempts[0]?.key).toBeTruthy();
      expect(attempts[0]?.body).toMatchObject({
        title: 'Submitted title',
        expected_revision: initialRevision,
      });
      expect(fixture.document.revision).toBe(initialRevision + 1);
      expect(fixture.boundary.unexpected).toEqual([]);
      expect(fixture.boundary.errors).toEqual([]);
    });
  }
}
