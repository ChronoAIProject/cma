import { expect, test } from '@playwright/test';
import { LocalStartup } from './agent-startup-fixtures';
import { LocalAgentV2 } from './agent-v2.fixture';

test('LOCAL compact Operations returns focus to the invoking command', async ({
  page,
  baseURL,
}) => {
  const fixture = new LocalAgentV2();
  const commands = ['First command', 'Second command', 'Third command'] as const;
  fixture.append({ type: 'turn_started', turn_sequence: 1 });
  for (const [index, title] of commands.entries()) {
    const call_id = `command-${index}`;
    fixture.append({
      type: 'tool_started',
      call_id,
      title,
      kind: 'execute',
      status: 'in_progress',
    });
    fixture.append({ type: 'tool_updated', call_id, title: null, status: 'completed' });
  }
  fixture.append({ type: 'turn_completed', turn_sequence: 1 });

  try {
    await fixture.route(page, baseURL!);
    await page.setViewportSize({ width: 390, height: 844 });
    await page.goto('/agents/agt_contract');
    await page.getByRole('button', { name: /^Ran 3 commands/ }).press('Enter');
    const dialog = page.getByRole('dialog', { name: 'Agent panel' });
    for (const [title, nextTitle] of [
      [commands[0], commands[1]],
      [commands[1], commands[2]],
    ] as const) {
      const tool = page.getByRole('article', { name: `Tool call: ${title}`, exact: true });
      const opener = tool.getByRole('button', { name: 'View in Operations', exact: true });
      await opener.press('Enter');
      await expect(dialog.getByRole('article', { name: `Operation: ${title}` })).toBeFocused();
      await page.keyboard.press('Escape');
      await expect(dialog).toBeHidden();
      await expect(opener).toBeFocused();
      await page.keyboard.press('Tab');
      const next = page.getByRole('article', { name: `Tool call: ${nextTitle}`, exact: true });
      await expect(next.getByRole('button', { name: new RegExp(nextTitle) })).toBeFocused();
    }
    expect(fixture.writes).toEqual([]);
  } finally {
    await fixture.close(page);
  }
});

for (const [width, height] of [
  [375, 812],
  [390, 844],
  [1600, 900],
] as const) {
  for (const theme of ['light', 'dark'] as const) {
    test(`LOCAL Screen and Files return focus at ${width}px in ${theme}`, async ({
      page,
      baseURL,
    }, info) => {
      const boundary = new LocalStartup();
      boundary.sandbox = { ...boundary.sandbox, status: 'pausing' };
      boundary.agent = {
        ...boundary.agent,
        sandbox: { ...boundary.agent.sandbox, status: 'pausing' },
      };
      await boundary.route(page, baseURL!);
      await page.setViewportSize({ width, height });
      await page.emulateMedia({ colorScheme: theme, reducedMotion: 'reduce' });
      await page.addInitScript((value) => localStorage.setItem('cma:appearance', value), theme);
      await page.goto(`/agents/${boundary.agent.id}`);
      await expect(page.locator('html')).toHaveCSS('color-scheme', theme);
      const opener = page.getByRole('button', { name: 'Show Agent computer', exact: true });
      const share = page.getByRole('button', { name: 'Share', exact: true });
      const more = page.getByRole('button', { name: 'More Agent actions', exact: true });
      const computer = page.getByRole('complementary', { name: 'Agent computer', exact: true });
      const screen = computer.getByRole('tab', { name: 'Screen', exact: true });
      const files = computer.getByRole('tab', { name: 'Files', exact: true });

      for (const view of ['Screen', 'Files'] as const) {
        await opener.press('Enter');
        await expect(screen).toHaveAttribute('aria-selected', 'true');
        if (view === 'Files') {
          await screen.press('End');
          await expect(files).toBeFocused();
          await expect(files).toHaveAttribute('aria-selected', 'true');
        }
        await computer
          .getByRole('button', {
            name: view === 'Screen' ? 'Close computer' : 'Close files',
            exact: true,
          })
          .press('Enter');
        await expect(computer).toBeHidden();
        await expect(opener).toBeFocused();
        await expect(opener).toHaveAttribute('aria-expanded', 'false');
        await expect(opener).not.toHaveCSS('box-shadow', 'none');
        await expect(opener).toBeInViewport();
        await page.screenshot({
          path: info.outputPath(`focus-after-${view.toLowerCase()}-close.png`),
        });
        await page.keyboard.press('Tab');
        await expect(share).toBeFocused();
        await page.keyboard.press('Tab');
        await expect(more).toBeFocused();
        await page.keyboard.press('Shift+Tab');
        await expect(share).toBeFocused();
        await page.keyboard.press('Shift+Tab');
        await expect(opener).toBeFocused();
      }
      await page.keyboard.press('Enter');
      await expect(screen).toHaveAttribute('aria-selected', 'true');
      expect(boundary.writes).toEqual([]);
      expect(boundary.errors).toEqual([]);
    });
  }
}
