import { expect, test } from '@playwright/test';
import { LocalStartup } from '../agent-startup-fixtures';

test.use({ baseURL: process.env.CMA_E2E_BASE_URL ?? 'http://127.0.0.1:4173' });

test('checks prompt support once per menu opening and discards a closed menu read', async ({
  page,
  baseURL,
}) => {
  if (!baseURL) throw new Error('Missing fixture server URL');
  const boundary = new LocalStartup();
  await boundary.route(page, baseURL);
  let reads = 0;
  let release: () => void = () => {};
  const closed = new Promise<void>((resolve) => {
    release = resolve;
  });
  await page.route('**/api/v1/agents/agt_contract/preferences', async (route) => {
    expect(route.request().method()).toBe('GET');
    const call = ++reads;
    if (call === 1) await closed;
    await route.fulfill({
      json: {
        revision: call,
        system_prompt: 'Synthetic instructions',
        prompt_pending: false,
        prompt_supported: call === 1,
      },
    });
  });
  try {
    await page.goto('/agents/agt_contract');
    const more = page.getByRole('button', { name: 'More Agent actions', exact: true });
    const prompt = page.getByRole('menuitem', { name: /^Update system prompt/ });
    await expect(more).toBeEnabled();
    expect(reads).toBe(0);
    await more.click();
    await expect(prompt).toContainText('Checking system prompt support');
    await expect.poll(() => reads).toBe(1);
    await page.keyboard.press('Escape');
    await expect(prompt).toHaveCount(0);

    await more.click();
    await expect(prompt).toContainText('This runtime does not support system prompt updates.');
    release();
    await expect(prompt).toHaveAttribute('aria-disabled', 'true');
    expect(reads).toBe(2);
  } finally {
    release();
  }
});
