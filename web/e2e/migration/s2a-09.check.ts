import { expect, test } from '@playwright/test';

for (const width of [390, 1600]) {
  test('composer suggestions retain textarea focus at ' + width + 'px', async ({ page }) => {
    await page.setViewportSize({ width, height: 800 });
    await page.emulateMedia({ reducedMotion: 'reduce' });
    await page.goto('/e2e/migration/s2a-09.fixture.html');

    const message = page.getByRole('textbox', { name: 'Message' });
    await message.fill('/');
    const suggestions = page.getByRole('listbox', { name: 'Agent commands' });
    await expect(suggestions).toBeVisible();
    await message.press('ArrowDown');
    const active = suggestions.getByRole('option', { name: /status/, selected: true });
    await expect(active).toBeVisible();
    const activeId = await active.getAttribute('id');
    expect(activeId).toBeTruthy();
    await expect(message).toHaveAttribute('aria-activedescendant', activeId!);
    await message.press('Enter');
    await expect(message).toHaveValue('/status ');
    await expect(message).toBeFocused();

    await message.fill('/research');
    await suggestions.getByRole('option', { name: /research/ }).click();
    await expect(message).toHaveValue('$research ');
    await expect(message).toBeFocused();
    await message.fill('/');
    await message.press('Escape');
    await expect(suggestions).toHaveCount(0);
    await expect(message).toBeFocused();
  });
}
