import { expect } from '@playwright/test';
import { open, oneCommand, press, sent } from './recovery-commands';
import { recoverMessage, retryStop, send, stop, stopping, input, test } from './recovery-project';

for (const action of ['send', 'cancel'] as const) {
  test(`LOCAL ${action} survives a reload while its answer is awaited`, async ({
    page,
    baseURL,
  }) => {
    const fixture = await open(page, baseURL!, action);
    try {
      fixture.hold = action;
      await press(page, action);
      await expect.poll(() => fixture.effects.size).toBe(1);
      await page.reload();
      await sent(page, action);
      // Opening the page again reads the receipt. It never sends the command.
      expect(
        (action === 'send' ? fixture.receiptReads : fixture.controlLookups).length,
      ).toBeGreaterThanOrEqual(1);
      await oneCommand(page, fixture, action, 1);
    } finally {
      fixture.release();
      await fixture.close(page);
    }
  });

  for (const second of ['click', 'keyboard'] as const)
    test(`LOCAL second ${action} press by ${second} while sending`, async ({ page, baseURL }) => {
      const fixture = await open(page, baseURL!, action);
      try {
        fixture.hold = action;
        const button = action === 'send' ? send(page) : stop(page);
        const key = action === 'send' ? 'Enter' : 'Escape';
        if (action === 'send') await input(page).fill('Exactly one message');
        await expect(button).toBeEnabled();
        if (second === 'click')
          // Both presses arrive before the page can redraw the button.
          await button.evaluate((element: HTMLButtonElement) => {
            element.click();
            element.click();
          });
        else {
          await input(page).press(key);
          await input(page).press(key);
        }
        await expect.poll(() => fixture.effects.size).toBe(1);
        // The answer is still awaited. Press once more where the button is.
        if (action === 'send') await input(page).press(key);
        else {
          await expect(stopping(page)).toBeDisabled();
          await stopping(page).click({ force: true });
          await input(page).press(key);
        }
        fixture.release();
        await sent(page, action);
        await oneCommand(page, fixture, action, 1);
      } finally {
        fixture.release();
        await fixture.close(page);
      }
    });
}

for (const reload of [false, true])
  test(`LOCAL send lost before admission goes out with the same key${reload ? ' after a reload' : ''}`, async ({
    page,
    baseURL,
  }) => {
    const fixture = await open(page, baseURL!, 'send');
    const recover = recoverMessage(page);
    try {
      fixture.drop = 'send';
      await press(page, 'send');
      await expect(recover).toBeEnabled({ timeout: 10_000 });
      if (reload) {
        await page.reload();
        await expect(recover).toBeEnabled();
        await expect.poll(() => fixture.receiptReads.length).toBeGreaterThanOrEqual(2);
      }
      // The page looks for the message by itself. Only a press sends it again.
      expect(fixture.receiptReads.length).toBeGreaterThanOrEqual(1);
      expect(fixture.writes).toHaveLength(1);
      await recover.click();
      await sent(page, 'send');
      await oneCommand(page, fixture, 'send', 2);
    } finally {
      await fixture.close(page);
    }
  });

test('LOCAL cancel reaches the next replica when the first is lost before admission', async ({
  page,
  baseURL,
  automatic,
}) => {
  const fixture = await open(page, baseURL!, 'cancel');
  try {
    fixture.drop = 'cancel';
    await press(page, 'cancel');
    if (!automatic) {
      await expect(retryStop(page)).toBeEnabled();
      expect(fixture.effects.size).toBe(0);
      await retryStop(page).click();
    }
    await sent(page, 'cancel');
    await oneCommand(page, fixture, 'cancel', 2);
  } finally {
    await fixture.close(page);
  }
});

test('LOCAL cancel lost before admission waits for a press after a reload', async ({
  page,
  baseURL,
}) => {
  const fixture = await open(page, baseURL!, 'cancel');
  try {
    fixture.drop = 'cancel';
    await press(page, 'cancel');
    await expect.poll(() => fixture.writes.length).toBe(1);
    await page.reload();
    await expect(retryStop(page)).toBeEnabled();
    await expect.poll(() => fixture.controlLookups.length).toBeGreaterThanOrEqual(1);
    expect(fixture.writes).toHaveLength(1);
    expect(fixture.effects.size).toBe(0);
    await retryStop(page).evaluate((element: HTMLButtonElement) => {
      element.click();
      element.click();
    });
    await sent(page, 'cancel');
    await oneCommand(page, fixture, 'cancel', 2);
  } finally {
    await fixture.close(page);
  }
});

test('LOCAL send with a lost answer leaves the box free and is found by one press', async ({
  page,
  baseURL,
}) => {
  const fixture = await open(page, baseURL!, 'send');
  try {
    fixture.lose = 'send';
    fixture.revealInputReceipt = false;
    await press(page, 'send');
    await expect(recoverMessage(page)).toBeEnabled({ timeout: 10_000 });
    await page.reload();
    await expect(recoverMessage(page)).toBeEnabled();
    await input(page).fill('A different message');
    await expect(send(page)).toBeEnabled();
    expect(fixture.writes).toHaveLength(1);
    fixture.revealInputReceipt = true;
    await recoverMessage(page).evaluate((element: HTMLButtonElement) => {
      element.click();
      element.click();
    });
    await sent(page, 'send');
    // The other message is still the person's draft.
    await expect(input(page)).toHaveText('A different message');
    await input(page).fill('');
    await oneCommand(page, fixture, 'send', 1);
  } finally {
    await fixture.close(page);
  }
});

test('LOCAL a quiet reconnect leaves no notice', async ({ page, baseURL }) => {
  const fixture = await open(page, baseURL!, 'cancel');
  // It stands on the page, and a log for screen readers says it once.
  const said = page.getByText('Live updates are reconnecting.');
  const notice = page.locator('#agent-manager-main').getByText('Live updates are reconnecting.');
  try {
    for (const stream of fixture.streams) stream.destroy();
    await expect.poll(() => fixture.reads.length).toBe(2);
    await expect.poll(() => fixture.streams.size).toBe(1);
    // The notice waits 2.5 s after the loss, by which time the stream is open again.
    await page.waitForTimeout(4000);
    await expect(stop(page)).toBeEnabled();
    await expect(said).toHaveCount(0);

    // A longer loss shows it. The new stream brings no event, and the notice goes all the same.
    fixture.tailRefusals.push(...Array<number>(20).fill(503));
    for (const stream of fixture.streams) stream.destroy();
    await expect(notice).toBeVisible();
    fixture.tailRefusals.length = 0;
    await expect.poll(() => fixture.streams.size, { timeout: 10_000 }).toBe(1);
    await expect(notice).toHaveCount(0);
    await expect(stop(page)).toBeEnabled();
  } finally {
    await fixture.close(page);
  }
});
