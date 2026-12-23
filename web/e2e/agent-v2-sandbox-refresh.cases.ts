import { expect, test } from '@playwright/test';
import { binding, LocalAgentV2 } from './agent-v2.fixture';

test('keeps Send and the Sandbox badge steady on the first poll after opening a task directly', async ({
  page,
  baseURL,
}) => {
  test.setTimeout(85_000);
  if (!baseURL) throw new Error('Missing loopback preview');
  const fixture = new LocalAgentV2();
  fixture.streamKeepAliveMs = 15_000;
  fixture.boundary.agent = {
    ...fixture.boundary.agent,
    status: 'ready',
    sandbox: { ...fixture.boundary.agent.sandbox, status: 'active' },
  };
  fixture.append({ type: 'turn_started', turn_sequence: 1 }, binding);
  fixture.append({ type: 'message', role: 'user', content: 'Review the checklist.' });
  fixture.append({ type: 'message', role: 'assistant', content: 'The checklist is ready.' });
  fixture.append({ type: 'turn_completed', turn_sequence: 1 });

  const sandboxPath = `/api/v1/sandboxes/${fixture.boundary.sandbox.id}`;
  const reads: number[] = [];
  const draft = 'Keep this draft.';
  try {
    await fixture.route(page, baseURL);
    await page.route(`**${sandboxPath}`, async (route) => {
      const status = reads.length === 1 ? 503 : 200;
      reads.push(status);
      await route.fulfill({
        status,
        json:
          status === 503
            ? { code: 'unavailable', status, detail: 'Sandbox temporarily unavailable.' }
            : fixture.boundary.sandbox,
      });
    });
    const failed = page.waitForResponse(
      (response) => new URL(response.url()).pathname === sandboxPath && response.status() === 503,
      { timeout: 75_000 },
    );
    await page.goto('/agents/agt_contract');
    const composer = page.getByRole('textbox', { name: 'Message', exact: true });
    const send = page.getByRole('button', { name: 'Send message', exact: true });
    const badge = page
      .locator('[data-agent-toolbar]')
      .getByText('Sandbox · Running', { exact: true });
    await expect(page.getByText('The checklist is ready.', { exact: true })).toBeVisible();
    await composer.fill(draft);
    await expect(send).toBeEnabled();
    await expect(badge).toBeVisible();
    expect(reads).toEqual([200]);

    const response = await failed;
    expect(await response.finished()).toBeNull();
    await page.evaluate(
      () =>
        new Promise<void>((resolve) =>
          requestAnimationFrame(() => requestAnimationFrame(() => resolve())),
        ),
    );
    // Read the current frame directly so the five-second retry cannot satisfy the assertions.
    expect(await send.isEnabled()).toBe(true);
    expect(await badge.isVisible()).toBe(true);
    expect(await page.getByText('Draft only', { exact: true }).count()).toBe(0);
    expect(await composer.inputValue()).toBe(draft);
    expect(reads).toEqual([200, 503]);
    expect(fixture.writes).toEqual([]);
  } finally {
    await fixture.close(page);
  }
});
