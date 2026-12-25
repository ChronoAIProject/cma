import { mkdirSync, writeFileSync } from 'node:fs';
import { join } from 'node:path';
import { expect, type Page, type TestInfo } from '@playwright/test';
import { LocalAgentV2, binding, cursor } from './agent-v2.fixture';

export const originalMessage =
  'Review the project and explain the next change. Preserve the original request, including this second line.\n请保留这条消息。';
export type Theme = 'dark' | 'light';
export async function appearance(page: Page, theme: Theme) {
  await page.setViewportSize({ width: 1440, height: 900 });
  await page.emulateMedia({ colorScheme: theme, reducedMotion: 'reduce' });
  await page.addInitScript((value) => localStorage.setItem('cma:appearance', value), theme);
}
export async function stoppedClock(page: Page) {
  const anchor = new Date('2026-01-02T03:04:05Z').getTime();
  await page.clock.install({ time: anchor - 60_000 });
  await page.clock.pauseAt(anchor);
  await page.addInitScript(() => {
    Math.random = () => 0;
  });
}
type DesktopReadsWindow = Window & {
  desktopFixture: { available: boolean; discoveryReads: number; sandboxReads: number };
};

export async function clockedDesktopReads(
  page: Page,
  desktopPath: string,
  sandbox: LocalAgentV2['boundary']['sandbox'],
) {
  await page.addInitScript(
    ({ desktopPath, sandbox }) => {
      const sandboxPath = '/api/v1/sandboxes/' + sandbox.id;
      const state = { available: false, discoveryReads: 0, sandboxReads: 0 };
      (window as unknown as DesktopReadsWindow).desktopFixture = state;
      const fetch = window.fetch.bind(window);
      function json(value: unknown, status = 200) {
        const headers = new Headers({ 'Content-Type': 'application/json' });
        if (status === 503) headers.set('Retry-After', '1');
        // Keep body delivery in JavaScript while virtual time crosses request deadlines.
        const stream = new ReadableStream<Uint8Array>({
          start(controller) {
            controller.enqueue(new TextEncoder().encode(JSON.stringify(value)));
            controller.close();
          },
        });
        return new Response(stream, { status, headers });
      }
      window.fetch = async (input, init) => {
        const url = new URL(input instanceof Request ? input.url : String(input), location.href);
        const method = init?.method ?? (input instanceof Request ? input.method : 'GET');
        if (url.origin === location.origin && method === 'GET') {
          if (url.pathname === sandboxPath) {
            state.sandboxReads++;
            return json(sandbox);
          }
          if (url.pathname === desktopPath) {
            state.discoveryReads++;
            return state.available
              ? json({ websocket_url: desktopPath + '/ws' })
              : json({ code: 'desktop_runtime_unavailable', detail: 'Synthetic unavailable' }, 503);
          }
        }
        return fetch(input, init);
      };
    },
    { desktopPath, sandbox },
  );
  return {
    discoveryReads: () =>
      page.evaluate(() => (window as unknown as DesktopReadsWindow).desktopFixture.discoveryReads),
    sandboxReads: () =>
      page.evaluate(() => (window as unknown as DesktopReadsWindow).desktopFixture.sandboxReads),
    makeAvailable: () =>
      page.evaluate(() => {
        (window as unknown as DesktopReadsWindow).desktopFixture.available = true;
      }),
  };
}

export async function liveHead(page: Page, fixture: LocalAgentV2) {
  await page.route('**/api/v2/agents/agt_contract/events/head', (route) =>
    route.fulfill({
      json: {
        object: 'cma.agent.event_head',
        schema_version: 1,
        agent_id: 'agt_contract',
        incarnation: 'a'.repeat(64),
        through_cursor: cursor(fixture.items.length),
        active_turn: null,
      },
    }),
  );
}
export function startingAgent(fixture: LocalAgentV2) {
  fixture.boundary.agent = {
    ...fixture.boundary.agent,
    status: 'starting',
    ready_at: undefined,
    owner_title: 'Review the project',
    worktree: { ...fixture.boundary.agent.worktree, status: 'creating' },
  };
  fixture.append({ type: 'message', role: 'user', content: originalMessage });
}
export function workingAgent(fixture: LocalAgentV2) {
  fixture.boundary.agent = {
    ...fixture.boundary.agent,
    owner_title: 'Review the project',
  };
  fixture.append({ type: 'turn_started', turn_sequence: 1 }, binding);
  fixture.append({ type: 'status_changed', from: 'ready', to: 'working' });
  fixture.append({ type: 'message', role: 'user', content: originalMessage });
  fixture.append({
    type: 'message',
    role: 'assistant',
    content: 'I’m reviewing the project files.',
  });
}
export async function capture(page: Page, info: TestInfo, name: string, theme: Theme) {
  await page.evaluate(() => document.fonts.ready);
  const root = process.env.CMA_REDESIGN_SCREENSHOTS;
  const directory = root ? join(root, theme) : info.outputPath(theme);
  mkdirSync(directory, { recursive: true });
  const file = join(directory, `${name}.png`);
  await page.screenshot({ path: file, animations: 'disabled' });
  writeFileSync(
    `${file}.json`,
    JSON.stringify(
      {
        commit: process.env.CMA_REDESIGN_COMMIT ?? 'working-tree',
        route: page.url(),
        fixture: name,
        theme,
        viewport: page.viewportSize(),
        zoom: await page.evaluate(() => document.documentElement.style.zoom || '100%'),
        reducedMotion: 'reduce',
      },
      null,
      2,
    ),
  );
}
export async function noClipping(page: Page) {
  expect(await page.evaluate(() => document.documentElement.scrollWidth <= innerWidth)).toBe(true);
  for (const panel of await page
    .locator(
      '.agent-status-panel, .agent-pending-panel, [aria-label="Message status"], .computer-recovery-panel, .agent-skills__catalog-failure',
    )
    .all()) {
    if (await panel.isVisible())
      expect(
        await panel.evaluate((element) => element.scrollWidth <= element.clientWidth + 1),
      ).toBe(true);
  }
}
export async function openSkillsModal(page: Page) {
  await page.getByRole('button', { name: 'More Agent actions', exact: true }).click();
  await page.getByRole('menuitem', { name: /^Update skills/ }).click();
  return page.getByRole('dialog', { name: 'Choose skills', exact: true });
}
