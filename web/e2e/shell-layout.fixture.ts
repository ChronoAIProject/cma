import { expect, type Locator, type Page } from '@playwright/test';
import { cursor, type LocalAgentV2 } from './agent-v2.fixture';

/** The collapsed sidebar's width: none on a phone (§9), the 56px rail elsewhere. */
export const rail = (viewport: number) => (viewport < 640 ? 0 : 56);

export async function settleShell(page: Page, viewport: number, sidebar: number) {
  // Both tracks must settle: the collapsed sidebar keeps its width when
  // resizing between phones, while the center still has a 300ms transition
  // to its new available width.
  await expect
    .poll(() =>
      page.evaluate(() => {
        const sidebar = document.querySelector('.frame__sidebar');
        const main = document.querySelector('.frame__center');
        if (!sidebar || !main) return null;
        const rail = sidebar.getBoundingClientRect();
        const center = main.getBoundingClientRect();
        return { rail: rail.width, right: center.right };
      }),
    )
    .toEqual({ rail: sidebar, right: viewport });
}

export async function routePolicy(page: Page) {
  await page.route('**/api/v2/ui/task-experience', (route) =>
    route.fulfill({
      json: {
        object: 'cma.ui.task_experience',
        schema_version: 1,
        account_id: 'local-owner',
        capabilities: {
          task_home_admission: true,
          desktop_enable: false,
          suggested_followup_admission: false,
          browser_takeover: false,
          replay_presentation: false,
        },
      },
    }),
  );
}

// The shell must observe the same event head as its loaded conversation snapshot.
export async function routeHead(page: Page, fixture: LocalAgentV2) {
  await routePolicy(page);
  await page.route('**/api/v2/agents/agt_contract/events/head', (route) =>
    route.fulfill({
      json: {
        object: 'cma.agent.event_head',
        schema_version: 1,
        agent_id: 'agt_contract',
        incarnation: 'a'.repeat(64),
        through_cursor: cursor(fixture.items.length),
        active_turn: fixture.items.some((item) => item.kind.type === 'turn_completed')
          ? null
          : (fixture.items.find((item) => item.kind.type === 'turn_started') ?? null),
      },
    }),
  );
}

export async function insideViewport(element: Locator) {
  await expect
    .poll(() =>
      element.evaluate((node) => {
        const box = node.getBoundingClientRect();
        return (
          box.width > 0 &&
          box.left >= 0 &&
          box.right <= innerWidth &&
          box.top >= 0 &&
          box.bottom <= innerHeight
        );
      }),
    )
    .toBe(true);
}
