import { expect, test } from '@playwright/test';
import { LocalAgentV2 } from './agent-v2.fixture';

test('LOCAL reload restores separate queued edits as read-only cards', async ({
  page,
  baseURL,
}, info) => {
  const fixture = new LocalAgentV2();
  fixture.queued.enabled = true;
  fixture.queued.admit('Original queued request');
  fixture.append(
    { type: 'turn_started', turn_sequence: 1 },
    { response_id: 'resp_active', command_id: 'cmd_active', turn_sequence: 1 },
  );
  try {
    await page.setViewportSize({ width: 1440, height: 900 });
    await page.emulateMedia({ reducedMotion: 'reduce' });
    await page.context().grantPermissions(['clipboard-read', 'clipboard-write']);
    await fixture.route(page, baseURL!);
    await page.goto('/agents/agt_contract');
    const opener = page.getByRole('button', { name: 'Edit queued message content' });
    const editor = page.getByRole('textbox', { name: 'Queued message', exact: true });
    const cards = page.getByRole('region', { name: 'Retained message draft', exact: true });
    for (const text of ['  第一份\n  ', 'Second edit']) {
      await opener.press('Enter');
      await editor.fill(text);
      await page.reload();
      await expect(cards.filter({ hasText: text.trim() })).toBeVisible();
      await expect(editor).toHaveCount(0);
    }
    await expect(cards).toHaveCount(2);
    for (const width of [1440, 390]) {
      await page.setViewportSize({ width, height: width === 1440 ? 900 : 844 });
      for (const theme of ['light', 'dark']) {
        await page.evaluate(
          (dark) => document.body.toggleAttribute('data-ds-dark-theme', dark),
          theme === 'dark',
        );
        await page.screenshot({ path: info.outputPath(`retained-reload-${width}-${theme}.png`) });
      }
    }
    const first = cards.filter({ hasText: '第一份' });
    await first.getByRole('button', { name: 'Copy draft' }).click();
    expect(await page.evaluate(() => navigator.clipboard.readText())).toBe('  第一份\n  ');
    await first.getByRole('button', { name: 'Dismiss' }).click();
    await page.reload();
    await expect(cards).toHaveCount(1);
    await expect(cards.getByRole('region', { name: 'Retained draft' })).toHaveText('Second edit');
    expect(fixture.writes).toEqual([]);
    expect(fixture.errors).toEqual([]);
  } finally {
    await fixture.close(page);
  }
});
