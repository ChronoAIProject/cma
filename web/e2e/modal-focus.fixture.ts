import type { Page } from '@playwright/test';
import { documentId, LocalDocuments } from './documents.fixture';

export async function setupModalDocuments(page: Page, baseURL: string) {
  const documents = new LocalDocuments();
  await documents.route(page, baseURL);
  await page.route('**/api/v1/documents/quota**', (route) =>
    route.fulfill({
      json: {
        state: 'ready',
        max_document_bytes: 1_048_576,
        deletion_available: true,
        document_count: { used: documents.exists ? 1 : 0, limit: 10 },
        retained_bytes: { used: 100, limit: 500 },
        retained_objects: { used: 1, limit: 10 },
      },
    }),
  );
  let refuseDeletion = true;
  await page.route(`**/api/v1/documents/${documentId}`, async (route) => {
    if (route.request().method() !== 'DELETE' || !refuseDeletion) return route.fallback();
    refuseDeletion = false;
    return route.fulfill({ status: 409, json: { code: 'document_revision_conflict' } });
  });
  const attempts: { title: string; key: string | undefined }[] = [];
  await page.route('**/api/v1/documents', async (route) => {
    const request = route.request();
    if (request.method() !== 'POST') return route.fallback();
    attempts.push({
      title: request.postDataJSON().title,
      key: request.headers()['idempotency-key'],
    });
    if (attempts.length === 1)
      return route.fulfill({ status: 503, json: { detail: 'Creation unavailable' } });
    return route.fallback();
  });
  await page.goto('/artifacts');
  return { documents, attempts };
}
