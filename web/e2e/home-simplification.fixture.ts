import { expect, type Locator, type Page } from '@playwright/test';
import { redesignHomeFixture, redesignTime, type HomeState } from './redesign-home.fixture';
import { starterTitle } from '../src/create/taskTemplateLabels.test-support';
import { expectShadow } from './helpers/shadow';

export async function expectActivityFocusRing(activity: Locator) {
  await expect(activity).toBeFocused();
  await expectShadow(activity);
  const ringFits = await activity.evaluate((element) => {
    const bounds = element.getBoundingClientRect();
    const clip = element.closest('.active-thinking')?.getBoundingClientRect();
    const ring = 4; // Outer spread in the shared focus-ring token.
    return (
      clip !== undefined &&
      bounds.top - ring >= clip.top &&
      bounds.bottom + ring <= clip.bottom &&
      bounds.left - ring >= clip.left &&
      bounds.right + ring <= clip.right
    );
  });
  expect(ringFits).toBe(true);
}

export async function selectHomeTemplate(page: Page, name: string) {
  const button = page.getByRole('button', { name: starterTitle(name), exact: true });
  if (await button.isVisible()) return button.press('Enter');
  await page.getByRole('button', { name: 'Templates', exact: true }).click();
  await page.getByRole('menuitem', { name, exact: true }).click();
}

export async function homeSimplificationFixture(
  page: Page,
  baseURL: string,
  state: HomeState = 'crew',
) {
  const local = await redesignHomeFixture(page, baseURL, state);
  const previews: string[] = [];
  await page.route('**/api/v1/agents/*/reply-preview', (route) => {
    expect(route.request().method()).toBe('GET');
    const id = new URL(route.request().url()).pathname.split('/').at(-2)!;
    previews.push(id);
    return route.fulfill({
      json: {
        status: id === local.boundary.agent.id ? 'ready' : 'none',
        agent_id: id,
        source_through_seq: 9,
        latest_assistant_reply:
          id === local.boundary.agent.id
            ? {
                text: 'A real recorded reply: 中文 <sample> — synthetic findings.',
                truncated: false,
                message_sequence: 3,
                turn_sequence: 1,
                appended_at: '2026-11-22T05:55:00Z',
              }
            : null,
      },
    });
  });
  return { ...local, previews, now: redesignTime };
}
