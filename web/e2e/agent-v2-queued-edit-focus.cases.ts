import { test, expect } from '@playwright/test';
import { LocalAgentV2 } from './agent-v2.fixture';

for (const viewport of [
  { width: 195, height: 422 },
  { width: 390, height: 440 },
  { width: 390, height: 844 },
]) {
  test(`LOCAL queued editor keeps focus rings visible at every stop at ${viewport.width}×${viewport.height}`, async ({
    page,
    baseURL,
  }) => {
    const fixture = new LocalAgentV2();
    fixture.queued.enabled = true;
    fixture.queued.admit('Review the handoff notes.\nInclude the next steps in the summary.');
    fixture.append(
      { type: 'turn_started', turn_sequence: 1 },
      { response_id: 'resp_active', command_id: 'cmd_active', turn_sequence: 1 },
    );
    try {
      await page.setViewportSize(viewport);
      await page.emulateMedia({ reducedMotion: 'reduce' });
      if (viewport.width === 195) {
        await page.addInitScript(() => localStorage.setItem('cma:system-text-size', 'large'));
      }
      await fixture.route(page, baseURL!);
      await page.goto('/agents/agt_contract');
      const card = page.getByRole('article', { name: 'Queued message 1', exact: true });
      await card.getByRole('button', { name: 'Edit queued message content' }).press('Enter');
      const editor = card.getByRole('textbox', { name: 'Queued message', exact: true });
      const attach = card.getByRole('button', { name: 'Attach files', exact: true });
      const cancel = card.getByRole('button', { name: 'Cancel', exact: true });
      const save = card.getByRole('button', { name: 'Save', exact: true });
      const stops = [editor, attach, cancel, save, cancel, attach, editor];

      for (const [index, stop] of stops.entries()) {
        const direction = index < 4 ? 'Tab' : 'Shift+Tab';
        await test.step(`${index === 0 ? 'Open editor' : direction} at stop ${index + 1}`, async () => {
          if (index > 0) await page.keyboard.press(direction);
          await expect(stop).toBeFocused();
          const isEditor = stop === editor;
          const ring = isEditor ? editor.locator('..') : stop;
          await expect
            .poll(() =>
              ring.evaluate(
                (node, outset) => {
                  const bounds = node.getBoundingClientRect();
                  let top = 0;
                  let bottom = innerHeight;
                  for (let parent = node.parentElement; parent; parent = parent.parentElement) {
                    const { overflowY } = getComputedStyle(parent);
                    if (overflowY === 'visible') continue;
                    const edge = parent.getBoundingClientRect().top + parent.clientTop;
                    top = Math.max(top, edge);
                    bottom = Math.min(bottom, edge + parent.clientHeight);
                  }
                  return Math.min(bounds.top - outset - top, bottom - bounds.bottom - outset);
                },
                isEditor ? 0 : 4,
              ),
            )
            .toBeGreaterThanOrEqual(-0.5);
        });
      }
    } finally {
      await fixture.close(page);
    }
  });
}
