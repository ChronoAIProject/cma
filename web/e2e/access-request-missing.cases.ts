import { expect, test } from '@playwright/test';
import { LocalStartup } from './agent-startup-fixtures';
import { observeActivityShifts } from './turn-activity-layout';

const unknown = 'review-'.padEnd(128, 'x');

for (const width of [1440, 390]) {
  for (const theme of ['light', 'dark'] as const) {
    for (const [service, label] of [
      ['api-github', 'GitHub'],
      [unknown, unknown],
    ] as const) {
      const kind = service === unknown ? 'identifier' : 'name';
      test(`LOCAL missing service by ${kind} at ${width}px in ${theme}`, async ({
        page,
        baseURL,
      }, info) => {
        await page.setViewportSize({ width, height: width === 1440 ? 900 : 844 });
        await page.emulateMedia({ colorScheme: theme, reducedMotion: 'reduce' });
        await page.addInitScript((value) => localStorage.setItem('cma:appearance', value), theme);
        const boundary = new LocalStartup();
        boundary.agent = { ...boundary.agent, reach: ['chrono-llm-public', 'ornn-api'] };
        await boundary.route(page, baseURL!);
        await page.route('**/api/v1/profile-authoring/services?view=requestable', (route) =>
          route.fulfill({ json: { view: 'requestable', complete: true, items: [] } }),
        );
        const request = {
          id: 'access-browser',
          agent_id: boundary.agent.id,
          status: 'pending',
          services: [service],
          reason: 'Synthetic request.',
        };
        await page.route('**/api/agent-manager/v1/agents/agt_contract/access-requests', (route) =>
          route.fulfill({ json: { items: [request] } }),
        );
        await page.goto('/agents/agt_contract');
        const title = `${label} (not connected)`;
        const dialog = page.getByRole('dialog', { name: title, exact: true });
        const heading = dialog.getByRole('heading', { name: title, exact: true });
        await expect(heading).toBeVisible();
        const close = dialog.getByRole('button', { name: 'Close' });
        await expect(close).toHaveCSS('width', width === 390 ? '44px' : '36px');
        await expect(dialog.getByText(`Connect ${label} before approving access.`)).toBeVisible();
        const list = dialog.getByRole('list', { name: 'Services to approve' });
        await expect(list.getByText(title, { exact: true })).toBeVisible();
        await expect(dialog.getByRole('button', { name: 'Approve' })).toHaveCount(0);
        await expect(dialog.getByRole('button', { name: 'Skip' })).toBeEnabled();
        await expect(dialog.getByText('Already granted (2)')).toBeVisible();
        const finish = await observeActivityShifts(page);
        const position = () => heading.evaluate((el) => el.getBoundingClientRect().x);
        const left = await position();
        await page.screenshot({
          path: info.outputPath(`missing-${kind}-${width}-${theme}.png`),
          fullPage: true,
          animations: 'disabled',
        });
        expect(
          await dialog.evaluate((el) => {
            const bounds = el.getBoundingClientRect();
            return (
              bounds.left >= 0 &&
              bounds.right <= innerWidth + 1 &&
              document.documentElement.scrollWidth <= innerWidth + 1 &&
              [el, ...el.querySelectorAll('h2, p, ul')].every(
                (node) => node.scrollWidth <= node.clientWidth + 1,
              )
            );
          }),
        ).toBe(true);
        await page.keyboard.press('Escape');
        const reopen = page.getByRole('button', { name: 'Review access request' });
        await expect(reopen).toBeFocused();
        await page.keyboard.press('Enter');
        await expect(heading).toBeVisible();
        expect(Math.abs((await position()) - left)).toBeLessThanOrEqual(1);
        await close.click();
        await expect(reopen).toBeFocused();
        await finish();
        expect(boundary.writes).toEqual([]);
        expect(boundary.errors).toEqual([]);
        expect(boundary.unexpected).toEqual([]);
      });
    }
  }
}
