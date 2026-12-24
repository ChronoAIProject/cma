import { expect } from '@playwright/test';
import { open, oneCommand, press, sent } from './recovery-commands';
import { recoverMessage, stop, test } from './recovery-project';

// Known product defects. Each case fails today and turns red once the defect is fixed:
// remove its mark and move it to single-command.check.ts. A title that names a mode has the
// defect in that mode only. A CI shard accepts no expected failure, so this file belongs to
// the local run of the suite only.

for (const reload of [false, true])
  test(`LOCAL send lost before admission is recovered${reload ? ' after a reload' : ''}`, async ({
    page,
    baseURL,
  }) => {
    test.fail(
      true,
      'A press must send the same body with the same key when the server does not know the key. ' +
        'Today it only reads the receipt, so the message is never sent and blocks every other one.',
    );
    const fixture = await open(page, baseURL!, 'send');
    const recover = recoverMessage(page);
    try {
      fixture.drop = 'send';
      await press(page, 'send');
      if (reload) {
        await expect.poll(() => fixture.writes.length).toBe(1);
        await page.reload();
        await expect(recover).toBeEnabled();
        await expect.poll(() => fixture.receiptReads.length).toBeGreaterThanOrEqual(1);
        // Opening the page again never sends the message by itself.
        expect(fixture.writes).toHaveLength(1);
        await recover.click();
      } else {
        // The first press may recover the message itself.
        const delivered = page.locator('.message--user').getByText('Sent', { exact: true });
        await expect(recover.or(delivered)).toBeVisible({ timeout: 10_000 });
        if (await recover.isVisible()) await recover.click();
      }
      await sent(page, 'send');
      await oneCommand(page, fixture, 'send', 2);
    } finally {
      await fixture.close(page);
    }
  });

test('LOCAL a quiet reconnect removes its notice', async ({ page, baseURL }) => {
  test.fail(
    true,
    'A successful reconnect must remove the notice. Today only a new event does, and a quiet ' +
      'response sends none.',
  );
  const fixture = await open(page, baseURL!, 'cancel');
  try {
    for (const stream of fixture.streams) stream.destroy();
    await expect.poll(() => fixture.reads.length).toBe(2);
    await expect.poll(() => fixture.streams.size).toBe(1);
    // The notice waits 2.5 s after the loss, by which time the stream is open again.
    await page.waitForTimeout(4000);
    await expect(stop(page)).toBeEnabled();
    await expect(page.getByText('Live updates are reconnecting.')).toHaveCount(0);
  } finally {
    await fixture.close(page);
  }
});

test('LOCAL a Stop press shows that it waits for the account check (defect without automatic recovery)', async ({
  page,
  baseURL,
  automatic,
}) => {
  test.fail(
    !automatic,
    'A press during the wait after a failed account check must show that it is waiting. ' +
      'Today the page stays the same and nothing is sent. Automatic recovery waits inside the ' +
      'first press, and the page shows it.',
  );
  const fixture = await open(page, baseURL!, 'cancel');
  try {
    let failedAt = 0;
    await page.route('**/auth/session', (route) => {
      if (failedAt && performance.now() - failedAt >= 500) return route.fallback();
      failedAt ||= performance.now();
      return route.fulfill({
        status: 503,
        headers: { 'retry-after': '1', 'cache-control': 'no-store' },
        json: {
          type: 'about:blank',
          status: 503,
          code: 'identity_unavailable',
          retryable: true,
        },
      });
    });
    await press(page, 'cancel');
    await expect.poll(() => failedAt).toBeGreaterThan(0);
    if (!automatic) {
      await expect(
        page.getByRole('alert').filter({ hasText: 'CMA had a problem on its side.' }),
      ).toBeVisible();
      // The server asked for one second. The client itself waits for three.
      await expect.poll(() => performance.now() - failedAt).toBeGreaterThanOrEqual(1100);
      await expect(stop(page)).toBeEnabled();
      await stop(page).click();
    }
    // Whatever the wait looks like, it is not the same button that offers Stop.
    await expect(stop(page).and(page.locator(':enabled'))).toHaveCount(0, { timeout: 1000 });
    // With automatic recovery the account check is still open at this point.
    expect(fixture.writes.length).toBeLessThanOrEqual(automatic ? 0 : 1);
  } finally {
    await fixture.close(page);
  }
});
