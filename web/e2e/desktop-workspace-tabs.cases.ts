import { test, expect } from '@playwright/test';
import { cursor, LocalAgentV2 } from './agent-v2.fixture';
import { desktopBoundary } from './desktop-rfb.fixture';

export function registerDesktopWorkspaceTabsCase() {
  test('LOCAL Workspace tabs and the 1180px sidebar threshold respect keyboard and manual choices', async ({
    page,
    baseURL,
  }) => {
    const fixture = new LocalAgentV2();
    const taskTitle = 'Review the desktop workspace';
    fixture.boundary.agent = { ...fixture.boundary.agent, desktop: true, owner_title: taskTitle };
    try {
      await page.setViewportSize({ width: 1180, height: 900 });
      await fixture.route(page, baseURL!);
      await desktopBoundary(page);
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
      await page.goto('/agents/agt_contract');
      await page.getByRole('button', { name: 'Show Agent computer', exact: true }).click();
      const sidebar = page.getByRole('complementary', {
        name: 'Application navigation',
        exact: true,
      });
      const computer = page.getByRole('complementary', { name: 'Agent computer', exact: true });
      const screen = computer.getByRole('tab', { name: 'Screen', exact: true });
      const files = computer.getByRole('tab', { name: 'Files', exact: true });
      await expect(screen).toHaveAttribute('aria-selected', 'true');
      await expect(screen).toHaveAttribute('tabindex', '0');
      await expect(files).toHaveAttribute('tabindex', '-1');
      await expect(computer.getByRole('tab', { name: 'Operations' })).toHaveCount(0);
      await screen.focus();
      await page.keyboard.press('End');
      await expect(files).toBeFocused();
      await expect(files).toHaveAttribute('aria-selected', 'true');
      await expect(screen).toHaveAttribute('tabindex', '-1');
      await expect(computer.getByRole('button', { name: 'Reconnect' })).toHaveCount(0);
      await page.keyboard.press('Home');
      await expect(screen).toBeFocused();
      await expect(computer.getByRole('button', { name: 'Reconnect' })).toBeVisible();
      await expect(sidebar).not.toHaveClass(/sidebar--collapsed/);
      await page.setViewportSize({ width: 1179, height: 900 });
      await expect(sidebar).toHaveClass(/sidebar--collapsed/);
      await page.getByRole('button', { name: 'Show sidebar', exact: true }).click();
      await expect(sidebar).not.toHaveClass(/sidebar--collapsed/);
      await page.setViewportSize({ width: 1100, height: 900 });
      await expect(sidebar).not.toHaveClass(/sidebar--collapsed/);
      await sidebar.getByRole('button', { name: 'Hide navigation', exact: true }).click();
      await page.setViewportSize({ width: 1440, height: 900 });
      await expect(sidebar).toHaveClass(/sidebar--collapsed/);
      const conversation = page.locator('.agent-surface');
      expect((await conversation.boundingBox())!.width).toBeGreaterThanOrEqual(420);
      const heading = conversation.getByRole('heading', { name: taskTitle, level: 1 });
      await expect(heading).toBeVisible();
      const title = heading.locator('.agent-toolbar__title');
      await expect(title).toBeVisible();
      await page.evaluate(() => document.fonts.ready);
      expect((await heading.boundingBox())!.width).toBeGreaterThanOrEqual(96);
      expect(
        await title.evaluate(
          (label) =>
            label.scrollWidth <= label.clientWidth && label.scrollHeight <= label.clientHeight,
        ),
      ).toBe(true);
      await computer.getByRole('button', { name: 'Close computer' }).click();
      await page.getByRole('button', { name: 'Show Agent computer' }).click();
      await expect(screen).toHaveAttribute('aria-selected', 'true');
      expect(fixture.writes).toEqual([]);
    } finally {
      await fixture.close(page);
    }
  });
}
