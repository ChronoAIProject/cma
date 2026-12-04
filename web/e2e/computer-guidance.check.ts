import { expect, test } from '@playwright/test';
import { LocalAgentV2, cursor } from './agent-v2.fixture';
import { appearance, liveHead } from './redesign-agent.fixture';

test('LOCAL the mobile Agent computer opens only when requested', async ({ page, baseURL }) => {
  const fixture = new LocalAgentV2();
  try {
    await page.setViewportSize({ width: 390, height: 900 });
    await fixture.route(page, baseURL!);
    await page.goto('/agents/agt_contract');

    const opener = page.getByRole('button', { name: 'Show Agent computer', exact: true });
    const computer = page.getByRole('complementary', { name: 'Agent computer', exact: true });
    await expect(opener).toHaveAttribute('aria-expanded', 'false');
    await expect(computer).toBeHidden();

    await opener.press('Enter');
    await expect(computer).toBeVisible();
    const files = computer.getByRole('tab', { name: 'Files', exact: true });
    const screen = computer.getByRole('tab', { name: 'Screen', exact: true });
    await expect(screen).toHaveAttribute('aria-selected', 'true');
    await files.click();
    await expect(files).toHaveAttribute('aria-selected', 'true');
    await screen.click();
    await expect(screen).toHaveAttribute('aria-selected', 'true');

    await computer.getByRole('button', { name: 'Close computer', exact: true }).click();
    await expect(computer).toBeHidden();
    await expect(opener).toHaveAttribute('aria-expanded', 'false');
    await page.getByRole('button', { name: 'Show navigation' }).press('Enter');
    await expect(page.getByRole('button', { name: /Account menu for/ })).toBeVisible();
    expect(fixture.writes).toEqual([]);
  } finally {
    await fixture.close(page);
  }
});

for (const width of [390, 1600]) {
  test(`LOCAL unavailable Computer explains policy and returns to the retained draft at ${width}px`, async ({
    page,
    baseURL,
  }, info) => {
    const fixture = new LocalAgentV2();
    const unavailable = {
      state: 'not_enabled',
      reason: 'browser_disabled',
      scope: 'agent_runtime',
      writable: false,
    };
    const unsupported = {
      state: 'unsupported',
      reason: 'not_supported_by_contract',
      scope: 'none',
      writable: false,
    };
    try {
      await page.setViewportSize({ width, height: 844 });
      await fixture.route(page, baseURL!);
      await page.route('**/api/v2/ui/task-experience', (route) =>
        route.fulfill({
          json: {
            object: 'cma.ui.task_experience',
            schema_version: 1,
            account_id: fixture.owner,
            capabilities: {
              task_home_admission: false,
              suggested_followup_admission: false,
              desktop_enable: false,
              browser_takeover: false,
              replay_presentation: false,
            },
          },
        }),
      );
      await page.route('**/api/v2/agents/agt_contract/events/head', (route) =>
        route.fulfill({
          json: {
            object: 'cma.agent.event_head',
            schema_version: 1,
            agent_id: 'agt_contract',
            incarnation: 'a'.repeat(64),
            through_cursor: cursor(0),
            active_turn: null,
          },
        }),
      );
      const environmentUrl =
        /\/api\/v1\/agents\/agt_contract\/environment(?:\?computer_recovery=true)?$/;
      await page.route(environmentUrl, (route) =>
        route.fulfill({
          json: {
            agent_id: 'agt_contract',
            policy_revision: 1,
            runtime_incarnation: 'b'.repeat(64),
            revalidate_at: null,
            files: { ...unavailable, reason: 'file_access_disabled', scope: 'mounted_home' },
            operation_output: unsupported,
            browser: unavailable,
            replay: unsupported,
            control: unsupported,
          },
        }),
      );
      await page.goto('/agents/agt_contract');
      const composer = page.getByRole('textbox', { name: 'Message', exact: true });
      await expect(composer).toBeEnabled();
      await composer.fill('Keep this unsent conversation draft');
      await expect(page.getByRole('button', { name: 'Send message', exact: true })).toBeEnabled();
      const entry = page.getByRole('button', { name: 'Show Agent computer', exact: true });
      await entry.click();
      const computer = page.getByRole('complementary', { name: 'Agent computer', exact: true });
      await computer.getByRole('tab', { name: 'Screen', exact: true }).click();
      const screen = computer.getByRole('tabpanel', { name: 'Screen', exact: true });
      await expect(screen.getByText('Live screen is not enabled', { exact: true })).toBeVisible();
      await expect(
        page
          .locator('[data-live-announcer] [aria-live="polite"]')
          .getByText('Live screen is not enabled', { exact: true })
          .last(),
      ).toBeAttached();
      await expect(screen).toContainText(
        'This service does not currently allow you to enable a live screen for this environment.',
      );
      await expect(screen).toContainText('You can continue the conversation');
      await expect(computer.getByRole('button', { name: 'Reconnect', exact: true })).toHaveCount(0);
      await expect(computer.getByRole('button', { name: 'Enable browser' })).toHaveCount(0);
      const help = screen.getByRole('button', { name: 'About Computer tools', exact: true });
      await screen.getByRole('button', { name: 'Back to conversation' }).focus();
      await page.keyboard.press('Tab');
      await expect(help).toBeFocused();
      await page.keyboard.press('Enter');
      const dialog = page.getByRole('dialog', { name: 'About Computer tools', exact: true });
      await expect(dialog).toBeVisible();
      await expect(dialog).toContainText('cannot enable a tool that this service does not allow');
      await expect(dialog).toContainText('Screen and file access are separate capabilities');
      await page.keyboard.press('Escape');
      await expect(dialog).toBeHidden();
      await expect(computer).toBeVisible();
      await expect(help).toBeFocused();
      await page.screenshot({ path: info.outputPath(`screen-guidance-${width}.png`) });
      await screen.getByRole('button', { name: 'Back to conversation' }).click();
      await expect(computer).toBeHidden();
      await expect(composer).toBeFocused();
      await expect(composer).toHaveValue('Keep this unsent conversation draft');
      await entry.click();
      await computer.getByRole('tab', { name: 'Files', exact: true }).click();
      const files = computer.getByRole('tabpanel', { name: 'Files', exact: true });
      const fileNotice = 'File browsing is not available for this environment.';
      await expect(files.getByText(fileNotice, { exact: true })).toBeVisible();
      await expect(
        page
          .locator('[data-live-announcer] [aria-live="polite"]')
          .getByText(fileNotice, { exact: true })
          .last(),
      ).toBeAttached();
      await expect(files).not.toContainText('Live screen is not enabled');
      await expect(files).not.toContainText('This service does not currently allow');
      const filesHelp = files.getByRole('button', { name: 'About Computer tools' });
      await filesHelp.focus();
      await page.keyboard.press('Enter');
      await expect(dialog).toBeVisible();
      await page.keyboard.press('Escape');
      await expect(dialog).toBeHidden();
      await expect(computer).toBeVisible();
      await expect(filesHelp).toBeFocused();
      await page.screenshot({ path: info.outputPath(`files-guidance-${width}.png`) });
      await files.getByRole('button', { name: 'Back to conversation' }).click();
      await expect(computer).toBeHidden();
      await expect(composer).toBeFocused();
      await expect(composer).toHaveValue('Keep this unsent conversation draft');
      await entry.click();
      await computer.getByRole('tab', { name: 'Screen', exact: true }).click();
      await help.click();
      await dialog.getByRole('link', { name: 'Guide to environments and Computer tools' }).click();
      await expect(
        page.getByRole('heading', { name: 'Environments and capacity', exact: true }),
      ).toBeFocused();
      await expect(page.getByRole('article')).toContainText('Reconnect cannot enable a capability');
      await page.goBack();
      await expect(composer).toHaveValue('Keep this unsent conversation draft');
      await expect(composer).toBeEnabled();
      expect(fixture.writes).toEqual([]);
      expect(fixture.boundary.writes).toEqual([]);
      expect(fixture.boundary.unexpected).toEqual([]);
      expect(fixture.errors).toEqual([]);
      expect(fixture.boundary.errors).toEqual([]);
    } catch (error) {
      console.log({
        body: await page.locator('body').innerText(),
        errors: fixture.errors,
        unexpected: fixture.boundary.unexpected,
      });
      throw error;
    } finally {
      await fixture.close(page);
    }
  });
}

for (const width of [390, 1600]) {
  for (const theme of ['light', 'dark'] as const) {
    test(`LOCAL temporarily unavailable Computer groups recovery at ${width}px in ${theme}`, async ({
      page,
      baseURL,
    }, info) => {
      const fixture = new LocalAgentV2();
      const unavailable = {
        state: 'temporarily_unavailable',
        reason: 'environment_unavailable',
        scope: 'agent_runtime',
        writable: false,
      };
      const unsupported = {
        state: 'unsupported',
        reason: 'not_supported_by_contract',
        scope: 'none',
        writable: false,
      };
      let reads = 0;
      try {
        await appearance(page, theme);
        await page.setViewportSize({ width, height: 844 });
        await fixture.route(page, baseURL!);
        await liveHead(page, fixture);
        await page.route(
          /\/api\/v1\/agents\/agt_contract\/environment(?:\?computer_recovery=true)?$/,
          (route) => {
            expect(route.request().method()).toBe('GET');
            reads += 1;
            return route.fulfill({
              json: {
                agent_id: 'agt_contract',
                policy_revision: 1,
                runtime_incarnation: 'b'.repeat(64),
                revalidate_at: null,
                files: {
                  state: 'available',
                  reason: 'authorized_mounted_home',
                  scope: 'mounted_home',
                  writable: true,
                },
                operation_output: unsupported,
                browser:
                  reads === 1
                    ? unavailable
                    : { ...unavailable, state: 'not_enabled', reason: 'browser_disabled' },
                replay: unsupported,
                control: unsupported,
              },
            });
          },
        );
        await page.route('**/api/v1/agents/agt_contract/files/tree**', (route) =>
          route.fulfill({ json: { path: '', entries: [] } }),
        );
        await page.goto('/agents/agt_contract');
        await page.getByRole('button', { name: 'Show Agent computer', exact: true }).click();
        const computer = page.getByRole('complementary', { name: 'Agent computer', exact: true });
        const screenTab = computer.getByRole('tab', { name: 'Screen', exact: true });
        const screen = computer.getByRole('tabpanel', { name: 'Screen', exact: true });
        const status = screen.getByRole('status');
        await expect(status).toHaveCount(1);
        await expect(
          status.getByText('Live screen is temporarily unavailable.', { exact: true }),
        ).toBeVisible();
        const retry = status.getByRole('button', { name: 'Try again', exact: true });
        await expect(computer.getByRole('button', { name: 'Try again', exact: true })).toHaveCount(
          1,
        );
        await expect(computer.getByRole('button', { name: 'Reconnect', exact: true })).toHaveCount(
          0,
        );
        await screenTab.focus();
        await page.keyboard.press('Tab');
        await page.keyboard.press('Tab');
        await expect(computer.getByRole('button', { name: 'Close computer' })).toBeFocused();
        await page.keyboard.press('Tab');
        await expect(retry).toBeFocused();
        await page.evaluate(() => document.fonts.ready);
        await page.screenshot({
          path: info.outputPath(`screen-recovery-${width}-${theme}.png`),
          animations: 'disabled',
        });
        await page.keyboard.press('Enter');
        await expect(screen.getByText('Live screen is not enabled', { exact: true })).toBeVisible();
        await expect(
          page
            .locator('[data-live-announcer] [aria-live="polite"]')
            .getByText('Live screen is not enabled', { exact: true })
            .last(),
        ).toBeAttached();
        expect(reads).toBe(2);
        await screenTab.focus();
        await page.keyboard.press('ArrowRight');
        const filesTab = computer.getByRole('tab', { name: 'Files', exact: true });
        await expect(filesTab).toBeFocused();
        await expect(filesTab).toHaveAttribute('aria-selected', 'true');
        await expect(computer.getByRole('tabpanel', { name: 'Files', exact: true })).toBeVisible();
        await expect(computer.getByRole('button', { name: 'New file', exact: true })).toBeVisible();
        expect(fixture.writes).toEqual([]);
        expect(fixture.boundary.writes).toEqual([]);
        expect(fixture.boundary.unexpected).toEqual([]);
        expect(fixture.errors).toEqual([]);
        expect(fixture.boundary.errors).toEqual([]);
      } finally {
        await fixture.close(page);
      }
    });
  }
}
