import { expect, test } from '@playwright/test';
import { LocalStartup } from './agent-startup-fixtures';
import { insideViewport } from './shell-layout.fixture';

for (const width of [390, 1600]) {
  for (const theme of ['light', 'dark'] as const) {
    test(`LOCAL permission mode explains each choice at ${width}px in ${theme}`, async ({
      page,
      baseURL,
    }, info) => {
      const boundary = new LocalStartup();
      await boundary.route(page, baseURL!);
      const initialSettings = {
        model: 'gpt-6',
        reasoning_effort: 'high',
        permission_mode: 'autonomous',
      };
      const selectedSettings = { ...initialSettings, permission_mode: 'guarded' };
      const writes: unknown[] = [];
      let confirmed = false;
      await page.route('**/api/agent-manager/v1/agents/agt_contract/settings', (route) => {
        const request = route.request();
        if (request.method() !== 'GET') {
          expect(request.method()).toBe('PATCH');
          writes.push(request.postDataJSON());
        }
        return route.fulfill({
          json: {
            ...(writes.length ? selectedSettings : initialSettings),
            pending: writes.length > 0 && !confirmed,
          },
        });
      });
      await page.setViewportSize({ width, height: 900 });
      await page.emulateMedia({ colorScheme: theme, reducedMotion: 'reduce' });
      await page.addInitScript((value) => localStorage.setItem('cma:appearance', value), theme);
      await page.goto('/agents/agt_contract');

      const composer = page.getByRole('form', { name: 'Message Agent' });
      await composer.getByRole('button', { name: /^Agent settings:/ }).click();
      const permission = composer.getByRole('button', { name: 'Permission mode', exact: true });
      await expect(permission).toHaveText('Autonomous');
      await expect(permission).toHaveAccessibleDescription('Current mode is Autonomous.');
      await expect(page.locator('html')).toHaveCSS('color-scheme', theme);
      await permission.press('Enter');

      const menu = page.getByRole('menu', { name: 'Permission mode' });
      const guarded = menu.getByRole('menuitemradio', { name: 'Guarded', checked: false });
      const autonomous = menu.getByRole('menuitemradio', { name: 'Autonomous', checked: true });
      await expect(autonomous).toBeFocused();
      for (const [option, description] of [
        [guarded, 'Asks before sensitive actions.'],
        [autonomous, 'Acts without routine approval.'],
      ] as const) {
        await expect(option).toHaveAccessibleDescription(description);
        const copy = option.getByText(description, { exact: true });
        await expect(copy).toBeVisible();
        await insideViewport(copy);
        expect(await copy.evaluate((node) => node.scrollWidth)).toBeLessThanOrEqual(
          await copy.evaluate((node) => node.clientWidth),
        );
      }
      await insideViewport(menu);
      await page.keyboard.press('ArrowUp');
      await expect(guarded).toBeFocused();
      await page.screenshot({ path: info.outputPath(`permission-mode-${width}-${theme}.png`) });
      await page.keyboard.press('Enter');
      await expect(menu).toHaveCount(0);
      await expect(permission).toHaveText('Guarded');
      await expect(permission).toBeFocused();
      await expect(permission).toHaveAccessibleDescription(
        'Current mode is Autonomous. Guarded is selected. Use Apply settings to confirm.',
      );
      await expect(composer.getByText('Unapplied changes to permission mode.')).toBeVisible();
      expect(writes).toEqual([]);
      const apply = composer.getByRole('button', { name: 'Apply settings' });
      await expect(apply).toBeEnabled();
      await page.screenshot({ path: info.outputPath(`permission-draft-${width}-${theme}.png`) });
      await apply.click();
      await expect(permission).toHaveAccessibleDescription(
        'Selected mode is Guarded. Settings confirmation is pending.',
      );
      confirmed = true;
      await expect(composer.getByText('Settings applied to this Agent.')).toBeVisible();
      await expect(permission).toHaveAccessibleDescription('Current mode is Guarded.');
      expect(writes).toEqual([selectedSettings]);
      expect(boundary.writes).toEqual([]);
      expect(boundary.unexpected).toEqual([]);
      expect(boundary.errors).toEqual([]);
    });
  }
}
