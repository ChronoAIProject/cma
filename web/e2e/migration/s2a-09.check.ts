import { expect, test } from '@playwright/test';
import axe from 'axe-core';
import { LocalStartup, localTime } from '../agent-startup-fixtures';

for (const width of [390, 1600]) {
  for (const theme of ['light', 'dark'] as const) {
    test(`LOCAL command suggestions retain editor focus at ${width}px in ${theme}`, async ({
      page,
      baseURL,
    }) => {
      const boundary = new LocalStartup();
      boundary.events = [
        {
          seq: 1,
          appended_at: localTime,
          kind: {
            type: 'available_commands_set',
            commands: [
              { name: 'goal', description: 'Set a persistent goal.' },
              { name: 'status', description: 'Inspect this session.' },
            ],
          },
        },
      ];
      await page.setViewportSize({ width, height: 900 });
      await page.addInitScript((value) => localStorage.setItem('cma:appearance', value), theme);
      await page.emulateMedia({ reducedMotion: 'reduce' });
      await boundary.route(page, baseURL!);
      await page.goto('/agents/agt_contract');
      const field = page.getByRole('textbox', { name: 'Message' });
      if (width === 390) {
        const close = page.getByRole('dialog', { name: 'Agent panel' }).getByRole('button', {
          name: 'Close computer',
        });
        await expect(field.or(close).first()).toBeVisible();
        if (await close.isVisible()) await close.click();
      }
      await field.fill('/');
      const list = page.getByRole('listbox', { name: 'Agent commands' });
      const goal = list.getByRole('option', { name: /persistent goal/ });
      const status = list.getByRole('option', { name: /Inspect this session/ });
      await expect(goal).toBeVisible();
      await expect(field).toHaveAttribute(
        'aria-activedescendant',
        (await goal.getAttribute('id')) ?? '',
      );
      await field.press('ArrowDown');
      await expect(status).toHaveAttribute('aria-selected', 'true');
      await expect(field).toHaveAttribute(
        'aria-activedescendant',
        (await status.getAttribute('id')) ?? '',
      );
      await expect(field).toBeFocused();
      await field.press('Tab');
      await expect(field).toHaveValue('/status ');
      await expect(field).toBeFocused();
      await expect(list).toHaveCount(0);
      await field.fill('/goal');
      await goal.click();
      await expect(field).toHaveValue('/goal ');
      await expect(field).toBeFocused();
      await field.fill('/no-match');
      await expect(page.locator('.composer-commands__empty')).toHaveText('No matching commands.');
      await expect(list).toHaveCount(0);
      await expect(field).not.toHaveAttribute('aria-controls');
      await expect(field).not.toHaveAttribute('aria-activedescendant');
      await expect(field).toBeFocused();
      await page.addScriptTag({ content: axe.source });
      const violations = await page.evaluate(async () =>
        (
          await (window as unknown as { axe: typeof axe }).axe.run('.composer-commands', {
            runOnly: ['aria-required-children'],
          })
        ).violations.map(({ id }) => id),
      );
      expect(violations).toEqual([]);
      await field.press('Escape');
      await expect(page.locator('.composer-commands')).toHaveCount(0);
      await expect(field).toBeFocused();
      await field.fill('/');
      await expect(goal).toBeVisible();
      await expect(field).toHaveAttribute('aria-controls', (await list.getAttribute('id'))!);
      await field.press('Escape');
      expect(boundary.writes).toEqual([]);
    });
  }
}
