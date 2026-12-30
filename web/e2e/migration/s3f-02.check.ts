import { expect, test } from '@playwright/test';
import { chooseStudioPlatform, nextStudioStep, setup } from '../channel-setup.fixture';

for (const width of [390, 1600]) {
  for (const theme of ['light', 'dark'] as const) {
    test(`Channel form reveals nested errors and retains the request at ${width}px in ${theme}`, async ({
      page,
      baseURL,
    }) => {
      await page.setViewportSize({ width, height: 1000 });
      await page.emulateMedia({ colorScheme: theme, reducedMotion: 'reduce' });
      await page.addInitScript((value) => localStorage.setItem('cma:appearance', value), theme);
      await setup(page, baseURL!);
      await expect(page.locator('html')).toHaveCSS('color-scheme', theme);
      await chooseStudioPlatform(page, 'Telegram', 'Relay');
      for (const [label, value] of [
        ['Channel name', 'Validation draft'],
        ['NyxID issuer', 'https://relay.example.test'],
        ['Signing key ID', 'fixture-signing'],
        ['Route IDs 1', 'fixture-route'],
      ] as const)
        await page.getByLabel(label, { exact: true }).fill(value);
      await nextStudioStep(page);
      await page.getByLabel('Provider agent key', { exact: true }).fill('fixture-provider');
      await page.getByLabel('Model', { exact: true }).fill('gpt-fixture');
      const expert = page.getByText('Advanced Agent tools and environment', { exact: true });
      await expert.press('Enter');
      await page.getByRole('button', { name: 'Add MCP server' }).press('Enter');
      const url = page.getByLabel('Server 1 URL', { exact: true });
      await url.fill('https://tools.example.test');
      await expert.press('Enter');
      const requests: { body: string | null; key: string | undefined }[] = [];
      await page.route('**/api/event-gateway/v1/channels', (route) => {
        if (route.request().method() !== 'POST') return route.fallback();
        requests.push({
          body: route.request().postData(),
          key: route.request().headers()['idempotency-key'],
        });
        return route.fulfill({
          status: requests.length === 1 ? 400 : 503,
          json: {
            detail:
              requests.length === 1
                ? '/profile/context/mcp_servers/0/url: Host is not allowed.'
                : 'Result unconfirmed.',
          },
        });
      });
      const create = page.getByRole('button', { name: 'Create channel', exact: true });
      const issues = page.getByRole('region', {
        name: 'Review these issues before creating the channel',
      });
      await nextStudioStep(page);
      await create.press('Enter');
      await expect(issues.getByRole('heading')).toBeFocused();
      await issues.getByRole('button', { name: /Host is not allowed/ }).press('Enter');
      await expect(url).toBeFocused();
      await expect(url).toHaveAccessibleDescription(/Host is not allowed/);
      await url.fill('https://corrected.example.test');
      await nextStudioStep(page);
      await create.click();
      await expect(issues).toContainText('Result unconfirmed.');
      expect(requests).toHaveLength(2);
      expect(requests[1]?.key).not.toBe(requests[0]?.key);
      await page.getByRole('button', { name: 'Retry same request' }).press('Enter');
      await expect.poll(() => requests.length).toBe(3);
      expect(requests[2]).toEqual(requests[1]);
    });
  }
}
