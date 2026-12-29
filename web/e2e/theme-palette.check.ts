import { test, expect, type Locator, type Page } from '@playwright/test';
import { LocalStartup } from './agent-startup-fixtures';
import { LocalUsageMetrics } from './usage-metrics.fixture';
import { expectReadableText } from './themeContrast';
import { expectShadow } from './helpers/shadow';
async function settle(page: Page, width: number) {
  await expect
    .poll(() =>
      page.locator('.frame__center').evaluate((node) => node.getBoundingClientRect().right),
    )
    .toBe(width);
  await page.evaluate(() => document.fonts.ready);
}

async function expectUnclippedFocus(control: Locator) {
  await expect(control.and(control.page().locator(':focus-visible'))).toBeFocused();
  await expectShadow(control);
  const inset = await control.evaluate((button) => {
    const scrollport = button.closest('.sidebar__navigation');
    if (!scrollport) throw new Error('Expected a sidebar navigation scrollport');
    const port = scrollport.getBoundingClientRect();
    const bounds = button.getBoundingClientRect();
    const left = port.left + scrollport.clientLeft;
    const top = port.top + scrollport.clientTop;
    return Math.min(
      bounds.left - left,
      bounds.top - top,
      left + scrollport.clientWidth - bounds.right,
      top + scrollport.clientHeight - bounds.bottom,
    );
  });
  // The outer shadow of the shared focus ring extends 4px past the button.
  expect(inset).toBeGreaterThanOrEqual(4);
}

for (const theme of ['light', 'dark'] as const) {
  for (const width of [1600, 390]) {
    test(`Account choices fit Large text in ${theme} at ${width}px`, async ({ page, baseURL }) => {
      await page.setViewportSize({ width, height: 900 });
      await page.emulateMedia({ colorScheme: theme, reducedMotion: 'reduce' });
      await page.addInitScript((appearance) => {
        localStorage.setItem('cma:appearance', appearance);
        localStorage.setItem('cma:system-text-size', 'large');
      }, theme);
      await new LocalStartup().route(page, baseURL!);
      await page.goto('/');
      if (width === 390) await page.getByRole('button', { name: 'Show navigation' }).click();
      await page.getByRole('button', { name: /Account menu for/ }).click();
      const account = page.getByRole('menu', { name: 'Account' });
      await page.evaluate(() => document.fonts.ready);
      for (const group of ['Appearance', 'System text size']) {
        const choices = account.getByRole('group', { name: group }).getByRole('menuitemradio');
        await expect(choices).toHaveCount(3);
        const layout = await choices.evaluateAll((items) =>
          items.map((item) => {
            const bounds = item.getBoundingClientRect();
            const label = item.querySelector('.menu__itemlabel');
            if (!label) throw new Error('Expected a visible choice label');
            const range = document.createRange();
            range.selectNodeContents(label);
            const text = range.getBoundingClientRect();
            return {
              left: bounds.left,
              right: bounds.right,
              width: bounds.width,
              top: bounds.top,
              centerDelta: Math.abs((text.left + text.right - bounds.left - bounds.right) / 2),
              fits:
                label.scrollWidth <= label.clientWidth &&
                label.scrollHeight <= label.clientHeight &&
                text.left >= bounds.left &&
                text.right <= bounds.right &&
                text.top >= bounds.top &&
                text.bottom <= bounds.bottom,
            };
          }),
        );
        for (const [index, item] of layout.entries()) {
          expect(item.width).toBeCloseTo(layout[0]!.width, 0);
          expect(item.top).toBe(layout[0]!.top);
          if (index > 0) expect(item.left).toBeGreaterThan(layout[index - 1]!.right);
          expect(item.centerDelta).toBeLessThan(1);
          expect(item.fits).toBe(true);
        }
      }
      await expect(
        account.getByRole('menuitemradio', { name: 'Large', exact: true }),
      ).toHaveAttribute('aria-checked', 'true');
    });

    test(`LOCAL theme palette ${theme} at ${width}px preserves canonical account and Usage`, async ({
      page,
      baseURL,
    }, info) => {
      await page.setViewportSize({ width, height: width === 390 ? 844 : 900 });
      await page.emulateMedia({ colorScheme: theme, reducedMotion: 'reduce' });
      await page.addInitScript((value) => localStorage.setItem('cma:appearance', value), theme);
      const boundary = new LocalStartup();
      const metrics = new LocalUsageMetrics();
      await boundary.route(page, baseURL!);
      await metrics.route(page);
      await metrics.session(page, ['use_own_sandboxes', 'create_sandbox']);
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
      await page.goto('/');
      await settle(page, width);
      const task = page.getByRole('textbox', { name: 'Your task', exact: true });
      await task.fill('Research the project and summarize the findings.');
      const send = page.getByRole('button', { name: 'Start task', exact: true });
      await expect(send).toBeEnabled();
      await expect(send).toHaveCSS('background-color', 'rgb(200, 243, 76)');
      await expect(send).toHaveCSS('color', 'rgb(20, 41, 18)');
      await expect(page.locator('.task-home__composer')).toHaveCSS(
        'background-color',
        theme === 'light' ? 'rgb(255, 255, 255)' : 'rgb(23, 32, 25)',
      );
      await expect(page.locator('.console__surface')).toHaveCSS(
        'background-color',
        theme === 'light' ? 'rgb(248, 249, 244)' : 'rgb(17, 22, 18)',
      );
      await expectReadableText(page.locator('.task-home'));
      await page.screenshot({ path: info.outputPath(`landing-${theme}-${width}.png`) });
      if (width === 390)
        await page.getByRole('button', { name: 'Show navigation', exact: true }).click();
      const nav = page.getByRole('complementary', { name: 'Application navigation' });
      await expect(nav.getByRole('link', { name: 'Settings', exact: true })).toHaveCount(0);
      await expect(
        nav.locator('.sidebar__actions').getByRole('button', { name: 'Settings', exact: true }),
      ).toHaveCount(0);
      await expect(nav.getByRole('button', { name: 'Settings', exact: true })).toHaveCount(0);
      await expect(
        nav.locator('.sidebar__account').getByRole('button', { name: /Account menu for/ }),
      ).toBeVisible();
      const filter = nav.getByRole('button', { name: 'Filter', exact: true });
      const mode = nav.getByRole('group', { name: 'Navigation view' });
      const environments = mode.getByRole('button', { name: 'Environments', exact: true });
      const tasks = mode.getByRole('button', { name: 'Tasks', exact: true });
      await expect(tasks).toHaveAttribute('aria-pressed', 'true');
      await expect(environments).toHaveAttribute('aria-pressed', 'false');
      await expectReadableText(mode);
      const tasksFill = await tasks.evaluate((button) => getComputedStyle(button).backgroundColor);
      const tasksShadow = await tasks.evaluate((button) => getComputedStyle(button).boxShadow);
      await expect(environments).not.toHaveCSS('background-color', tasksFill);
      await environments.hover();
      await expect(environments).not.toHaveCSS('background-color', tasksFill);
      await expectReadableText(mode);
      await tasks.hover();
      await expect(tasks).not.toHaveCSS('background-color', tasksFill);
      await expectReadableText(mode);
      await filter.click();
      const filters = nav.getByRole('group', { name: 'Navigation filters' });
      await expect(filters.getByRole('button', { name: 'Navigation scope' })).toBeVisible();
      await expect(filters.getByRole('button', { name: 'Agent status filter' })).toBeVisible();
      await page.keyboard.press('Shift+Tab');
      await expectUnclippedFocus(environments);
      await expectReadableText(filters);
      await page.screenshot({ path: info.outputPath(`tasks-panel-${theme}-${width}.png`) });
      await page.keyboard.press('Enter');
      await expect(environments).toBeFocused();
      await expect(environments).toHaveAttribute('aria-pressed', 'true');
      await expect(tasks).toHaveAttribute('aria-pressed', 'false');
      await expect(filters).toBeHidden();
      await expect(filter).toHaveAttribute('aria-expanded', 'false');
      await expect(environments).toHaveCSS('background-color', tasksFill);
      await expect(tasks).not.toHaveCSS('background-color', tasksFill);
      await expectUnclippedFocus(environments);
      await expect(environments).not.toHaveCSS('box-shadow', tasksShadow);
      await expectReadableText(mode);
      await page.screenshot({ path: info.outputPath(`environments-${theme}-${width}.png`) });
      await environments.hover();
      await expect(environments).not.toHaveCSS('background-color', tasksFill);
      await expectReadableText(mode);
      await filter.hover();
      await page.keyboard.press('Shift+Tab');
      await expect(tasks).toBeFocused();
      await page.keyboard.press('Enter');
      await expect(tasks).toHaveAttribute('aria-pressed', 'true');
      await expectUnclippedFocus(tasks);
      await page.screenshot({ path: info.outputPath(`tasks-focus-${theme}-${width}.png`) });
      await page.keyboard.press('Tab');
      await expectUnclippedFocus(environments);
      await page.keyboard.press('Tab');
      await expectUnclippedFocus(filter);
      await page.screenshot({ path: info.outputPath(`filter-focus-${theme}-${width}.png`) });
      const account = page.getByRole('button', { name: /Account menu for/ });
      await account.click();
      const menu = page.getByRole('menu', { name: 'Account' });
      const appearances = menu.getByRole('group', { name: 'Appearance', exact: true });
      await expect(appearances.getByRole('menuitemradio')).toHaveCount(3);
      await expect(menu.getByRole('menuitem', { name: 'Settings', exact: true })).toHaveCount(0);
      const selectedAppearance = appearances.getByRole('menuitemradio', {
        name: theme === 'light' ? 'Light' : 'Dark',
        exact: true,
      });
      const selectedSize = menu
        .getByRole('group', { name: 'System text size' })
        .getByRole('menuitemradio', { name: 'Medium', exact: true });
      for (const choice of [selectedAppearance, selectedSize]) {
        await expect(choice).toHaveAttribute('aria-checked', 'true');
        await expect(choice).toHaveCSS(
          'color',
          theme === 'light' ? 'rgb(23, 35, 24)' : 'rgb(240, 244, 235)',
        );
        await expect(choice).toHaveCSS('font-weight', '600');
        await expect(choice).toHaveCSS('text-decoration-line', 'none');
      }
      await expectReadableText(menu);
      await page.screenshot({ path: info.outputPath(`account-${theme}-${width}.png`) });
      // Existing canonical radio behavior, including live System changes, is retained.
      await appearances.getByRole('menuitemradio', { name: 'System', exact: true }).click();
      await page.emulateMedia({
        colorScheme: theme === 'dark' ? 'light' : 'dark',
        reducedMotion: 'reduce',
      });
      await expect
        .poll(() => page.locator('body').getAttribute('data-ds-dark-theme'))
        .toBe(theme === 'dark' ? null : '');
      await selectedAppearance.click();
      await expect
        .poll(() => page.evaluate(() => localStorage.getItem('cma:appearance')))
        .toBe(theme);
      await menu.getByRole('menuitem', { name: 'Usage', exact: true }).click();
      const usage = page.getByRole('dialog', { name: 'Your usage' });
      await expect(
        usage.getByRole('button', { name: 'Research Sandbox', exact: true }),
      ).toBeVisible();
      await expect(usage.getByLabel('Current allocation for this selection')).toBeVisible();
      await expectReadableText(usage);
      await usage.getByRole('tab', { name: 'Resource usage', exact: true }).click();
      await expect(usage.getByRole('region', { name: 'Allocated capacity now' })).toBeVisible();
      expect(metrics.creates.every((report) => !report.admin)).toBe(true);
      await expectReadableText(usage);
      await usage.locator('.modal__body').evaluate((node) => {
        node.scrollTop = 0;
      });
      await expect(usage.getByRole('button', { name: 'Close', exact: true })).toBeInViewport();
      await page.screenshot({ path: info.outputPath(`usage-${theme}-${width}.png`) });
      await page.keyboard.press('Escape');
      await expect(usage).not.toBeVisible();
      await expect(account).toBeFocused();
      await expect(task).toHaveValue('Research the project and summarize the findings.');
      // Legacy redirects and their notice are develop's, not an alternative Settings UI.
      await page.goto('/settings/general');
      await expect(page).toHaveURL(/\/usage$/);
      const notice = usage.getByText('Appearance is now in your account menu.', { exact: true });
      await expect(notice).toBeVisible();
      await expect(
        usage.getByRole('button', { name: 'Research Sandbox', exact: true }),
      ).toBeVisible();
      await expectReadableText(usage);
      await page.screenshot({ path: info.outputPath(`appearance-notice-${theme}-${width}.png`) });
      expect(await page.evaluate(() => document.documentElement.scrollWidth <= innerWidth)).toBe(
        true,
      );
      expect(boundary.writes).toEqual([]);
      expect(boundary.errors).toEqual([]);
    });
  }
}
