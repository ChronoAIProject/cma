import { expect, type Page } from '@playwright/test';
import { LocalDocuments, documentId } from './documents.fixture';

const spareId = `doc_${'b'.repeat(32)}`;
const secondId = `doc_${'c'.repeat(32)}`;
const listPath = '/api/v1/documents';
const sparePath = `${listPath}/${spareId}`;

export async function documentCapacityAppearance(
  page: Page,
  width: number,
  theme: 'light' | 'dark',
) {
  await page.setViewportSize({ width, height: 900 });
  await page.addInitScript(
    (appearance) => localStorage.setItem('cma:appearance', appearance),
    theme,
  );
}

export async function routeDocumentCapacity(
  page: Page,
  baseURL: string,
  limit: { count: number } | { bytes: number },
) {
  const fixture = new LocalDocuments();
  fixture.markdown = 'Original';
  const initialBytes = Buffer.byteLength(fixture.markdown);
  const retained = new Map([[spareId, initialBytes]]);
  const spare = { ...fixture.document, id: spareId, title: 'Spare document', revision: 1 };
  if ('bytes' in limit) retained.set(documentId, initialBytes);
  fixture.registryDocuments = 'count' in limit ? [spare] : [spare, { ...fixture.document }];
  await fixture.route(page, baseURL);
  const attempts: { body: { title: string; markdown: string }; key?: string; projected: number }[] =
    [];
  let refusalGate: Promise<void> | undefined;
  const holdRefusal = () => {
    let release!: () => void;
    refusalGate = new Promise<void>((resolve) => {
      release = resolve;
    });
    return release;
  };

  await page.route(`**${sparePath}`, async (route) => {
    const request = route.request();
    if (request.method() !== 'DELETE') return route.fallback();
    expect(request.postDataJSON()).toEqual({ expected_revision: spare.revision });
    expect(request.headers()['idempotency-key']).toBeTruthy();
    expect(retained.delete(spareId)).toBe(true);
    fixture.registryDocuments = fixture.registryDocuments!.filter((item) => item.id !== spareId);
    await route.fulfill({
      json: { id: spareId, revision: spare.revision + 1, deleted_at: spare.created_at },
    });
  });

  const creating = 'count' in limit;
  await page.route(`**${listPath}${creating ? '' : `/${documentId}`}`, async (route) => {
    const request = route.request();
    if (request.method() !== (creating ? 'POST' : 'PATCH')) return route.fallback();
    const body = request.postDataJSON() as (typeof attempts)[number]['body'];
    const bytes = Buffer.byteLength(body.markdown);
    const projected = creating
      ? retained.size + 1
      : [...retained.values()].reduce((sum, size) => sum + size, bytes);
    attempts.push({ body, key: request.headers()['idempotency-key'], projected });
    if (projected > (creating ? limit.count : limit.bytes)) {
      await refusalGate;
      await route.fulfill({
        status: 429,
        contentType: 'application/problem+json',
        json: { code: 'document_capacity', detail: 'Document capacity reached' },
      });
      return;
    }
    if (creating) {
      const id = retained.has(documentId) ? secondId : documentId;
      retained.set(id, bytes);
      fixture.document.id = id;
      fixture.registryDocuments = [
        ...fixture.registryDocuments!,
        { ...fixture.document, title: body.title },
      ];
    } else {
      // Each distinct saved revision keeps its source bytes.
      retained.set(documentId, retained.get(documentId)! + bytes);
    }
    await route.fallback();
  });
  return { fixture, attempts, holdRefusal };
}

export async function deleteSpareDocument(page: Page) {
  // Deletion uses the existing API contract. The editor has no delete control.
  const status = await page.evaluate(async (path) => {
    const response = await fetch(path, {
      method: 'DELETE',
      headers: { 'Content-Type': 'application/json', 'Idempotency-Key': crypto.randomUUID() },
      body: JSON.stringify({ expected_revision: 1 }),
    });
    return response.status;
  }, sparePath);
  expect(status).toBe(200);
}
