import { expect } from '@playwright/test';
import { open, oneCommand, press, sent } from './recovery-commands';
import { recoverMessage, stop, test } from './recovery-project';

// Known product defects. Each case fails today and turns red once the defect is fixed:
// remove its mark and move it to single-command.check.ts. A CI shard accepts no expected
// failure, so this file belongs to the local run of the suite only.

for (const reload of [false, true])
  test(`LOCAL send lost before admission is recovered${reload ? ' after a reload' : ''}`, async ({
    page,
    baseURL,
  }) => {
    test.fail(
      true,
      'Recovery only reads the receipt, so a message that no replica admitted is never sent.',
    );
    const fixture = await open(page, baseURL!, 'send');
    try {
      fixture.drop = 'send';
      await press(page, 'send');
      await expect(recoverMessage(page)).toBeEnabled({ timeout: 10_000 });
      if (reload) {
        await page.reload();
        await expect(recoverMessage(page)).toBeEnabled();
      }
      await recoverMessage(page).click();
      await sent(page, 'send');
      await oneCommand(page, fixture, 'send', 2);
    } finally {
      await fixture.close(page);
    }
  });

test('LOCAL a quiet reconnect removes its notice', async ({ page, baseURL }) => {
  test.fail(true, 'Only a new event removes the notice, and a quiet response sends none.');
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
