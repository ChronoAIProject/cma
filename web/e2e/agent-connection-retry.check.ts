import { expect, test } from '@playwright/test';
import { LocalAgentV2 } from './agent-v2.fixture';
import { insideViewport } from './shell-layout.fixture';

for (const width of [390, 1600]) {
  for (const theme of ['light', 'dark'] as const) {
    test(`LOCAL early connection retry preserves the draft at ${width}px in ${theme}`, async ({
      page,
      baseURL,
    }, info) => {
      const fixture = new LocalAgentV2();
      const retryAfterSeconds = 5;
      const checks: number[] = [];
      try {
        await page.setViewportSize({ width, height: width === 390 ? 844 : 900 });
        await page.emulateMedia({ colorScheme: theme, reducedMotion: 'reduce' });
        await page.addInitScript((value) => localStorage.setItem('cma:appearance', value), theme);
        await fixture.route(page, baseURL!);
        await page.route('**/auth/connections/check', async (route) => {
          expect(route.request().method()).toBe('POST');
          checks.push(performance.now());
          if (checks.length !== 1) return route.fallback();
          await route.fulfill({
            status: 429,
            headers: { 'Retry-After': String(retryAfterSeconds) },
            json: { code: 'rate_limited' },
          });
        });

        await page.goto('/agents/agt_contract');
        const field = page.getByRole('textbox', { name: 'Message', exact: true });
        const send = page.getByRole('button', { name: 'Send message', exact: true });
        const retry = page.getByRole('button', { name: 'Retry connections', exact: true });
        const draft = 'Keep this draft while connections are checked.';
        await field.fill(draft);
        await expect(send).toBeDisabled();
        await retry.click();
        const queued = page.getByRole('alert').filter({ hasText: 'Connection check scheduled' });
        await expect(queued).toBeVisible();
        await expect(retry).toBeDisabled();
        expect(checks).toHaveLength(1);
        await expect(field).toHaveValue(draft);
        await insideViewport(queued);
        await page.screenshot({ path: info.outputPath(`retry-queued-${width}-${theme}.png`) });

        await expect(send).toBeEnabled({ timeout: 10_000 });
        expect(checks).toHaveLength(2);
        expect(checks[1]! - checks[0]!).toBeGreaterThanOrEqual(retryAfterSeconds * 1000);
        await expect(queued).toBeHidden();
        await expect(field).toHaveValue(draft);
        await page.screenshot({ path: info.outputPath(`retry-ready-${width}-${theme}.png`) });
        expect(fixture.writes).toEqual([]);
        expect(fixture.boundary.writes).toEqual([]);
        expect(fixture.boundary.unexpected).toEqual([]);
        expect(fixture.boundary.errors).toEqual([]);
        expect(fixture.errors).toEqual([]);
      } finally {
        await fixture.close(page);
      }
    });
  }
}
