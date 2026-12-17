import { test, expect } from '@playwright/test';
import { LocalAgentV2 } from './agent-v2.fixture';

for (const theme of ['light', 'dark'] as const) {
  test(`LOCAL compact Operations keeps Completed on one line in ${theme}`, async ({
    page,
    baseURL,
  }) => {
    const fixture = new LocalAgentV2();
    const command = 'Check the generated report and confirm the expected totals';
    const finishedAt = new Date(Date.parse(fixture.started) + 120_000).toISOString();
    fixture.append({ type: 'turn_started', turn_sequence: 1 });
    fixture.append({
      type: 'tool_started',
      call_id: 'check',
      title: command,
      kind: 'execute',
      status: 'in_progress',
    });
    fixture.append(
      {
        type: 'tool_updated',
        call_id: 'check',
        title: null,
        status: 'completed',
        output: { text: 'Recorded check output', truncated: false },
      },
      null,
      finishedAt,
    );
    fixture.append({ type: 'turn_completed', turn_sequence: 1 }, null, finishedAt);
    try {
      await page.setViewportSize({ width: 390, height: 844 });
      await page.emulateMedia({ reducedMotion: 'reduce' });
      await page.addInitScript((value) => localStorage.setItem('cma:appearance', value), theme);
      await fixture.route(page, baseURL!);
      await page.goto('/agents/agt_contract');
      await page.getByRole('button', { name: 'Terminal output', exact: true }).press('Enter');
      const operation = page.getByRole('article', { name: `Operation: ${command}`, exact: true });
      const result = operation.getByText('Completed', { exact: true });
      await expect(result).toBeVisible();
      await expect(operation.getByTitle('Recorded tool interval')).toBeVisible();
      await page.evaluate(() => document.fonts.ready);
      expect(
        await result.evaluate((label) => {
          const text = document.createRange();
          text.selectNodeContents(label);
          return text.getClientRects().length;
        }),
      ).toBe(1);
      await expect(operation.getByLabel('Recorded output')).toHaveText('Recorded check output');
      expect(await page.evaluate(() => document.documentElement.scrollWidth)).toBe(390);
    } finally {
      await fixture.close(page);
    }
  });
}
