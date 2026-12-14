import { expect, type Page } from '@playwright/test';

export async function holdInventoryRetry(page: Page) {
  let started = 0;
  let completed = 0;
  let release!: () => void;
  const held = new Promise<void>((resolve) => {
    release = resolve;
  });
  page.on('requestfinished', (request) => {
    if (
      request.method() === 'GET' &&
      new URL(request.url()).pathname === '/api/v1/agents/provenance'
    )
      completed++;
  });
  await page.route('**/api/v1/agents/provenance**', async (route) => {
    const attempt = ++started;
    if (attempt === 2) await held;
    await route.fulfill(
      attempt < 3 ? { status: 503, json: { code: 'unavailable' } } : { json: { items: [] } },
    );
  });
  return {
    release,
    expectStarted: (count: number) =>
      expect.poll(() => started, { message: 'Inventory GETs started' }).toBe(count),
    expectCompleted: (count: number) =>
      expect.poll(() => completed, { message: 'Inventory GETs completed' }).toBe(count),
  };
}
