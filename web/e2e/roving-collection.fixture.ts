import { expect, type Page } from '@playwright/test';
import { LocalStartup, localTime } from './agent-startup-fixtures';

export type Appearance = {
  readonly width: number;
  readonly theme: 'light' | 'dark';
  readonly motion: 'no-preference' | 'reduce';
};

export async function openCollections(
  page: Page,
  baseURL: string,
  { width, theme, motion }: Appearance,
  count: number,
) {
  const boundary = new LocalStartup();
  boundary.sandbox = { ...boundary.sandbox, name: 'Collection sandbox', status: 'active' };
  const agent = boundary.workspace.agents[0]!;
  boundary.workspace = {
    ...boundary.workspace,
    status: 'ready',
    agents: Array.from({ length: count }, (_, index) => ({
      ...agent,
      id: index === 0 ? agent.id : `agt_collection_${String(index).padStart(2, '0')}`,
      status: 'ready' as const,
      title: 'Collection task',
    })),
  };
  await page.setViewportSize({ width, height: 900 });
  await page.emulateMedia({ colorScheme: theme, reducedMotion: motion });
  await page.addInitScript((value) => localStorage.setItem('cma:appearance', value), theme);
  await boundary.route(page, baseURL);
  boundary.otherAgents = boundary.workspace.agents.slice(1).map((row) => ({
    ...boundary.agent,
    id: row.id,
    title: row.title,
    status: row.status,
  }));
  await page.route(/\/api\/v1\/agents\/agt_collection_[0-9]+(?:\/provenance)?$/, (route) => {
    const [, , , , id, resource] = new URL(route.request().url()).pathname.split('/');
    const detail = boundary.otherAgents.find((row) => row.id === id);
    if (route.request().method() !== 'GET' || detail === undefined) return route.fallback();
    switch (resource) {
      case undefined:
        return route.fulfill({ json: detail });
      case 'provenance':
        return route.fulfill({
          json: { agent_id: id, created_at: localTime, creation_origin: 'legacy_unknown' },
        });
      default:
        return route.fallback();
    }
  });
  await page.goto('/agent-manager');
  if (width === 390) await page.getByRole('button', { name: 'Show navigation' }).click();
  await expect(page.locator('html')).toHaveCSS('color-scheme', theme);
  return boundary;
}

export function expectReadOnly(boundary: LocalStartup) {
  expect(boundary.writes).toEqual([]);
  expect(boundary.unexpected).toEqual([]);
  expect(boundary.errors).toEqual([]);
}
