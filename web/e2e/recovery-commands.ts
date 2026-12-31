import { expect, type Page } from '@playwright/test';
import { binding } from './agent-v2.fixture';
import {
  checkStop,
  recoverMessage,
  retryStop,
  input,
  send,
  stop,
  stopping,
} from './recovery-project';
import { ReplicaFixture } from './replica-recovery.fixture';

type Action = 'send' | 'cancel';
const text = 'Exactly one message';

/** Open the conversation with a response to stop, or ready for a message. */
export async function open(page: Page, baseURL: string, action: Action) {
  const fixture = new ReplicaFixture();
  if (action === 'cancel') fixture.append({ type: 'turn_started', turn_sequence: 1 }, binding);
  try {
    await fixture.route(page, baseURL);
    await page.goto('/agents/agt_contract');
    await expect(input(page)).toBeVisible();
    await expect.poll(() => fixture.streams.size).toBe(1);
    if (action === 'cancel') await expect(stop(page)).toBeEnabled();
    return fixture;
  } catch (error) {
    await fixture.close(page);
    throw error;
  }
}

export async function press(page: Page, action: Action) {
  if (action === 'send') await input(page).fill(text);
  await (action === 'send' ? send(page) : stop(page)).click();
}

/**
 * The server has just accepted the Stop and the response still runs. The page only waits.
 * "Check status" is right in later moments: after 30 seconds without an end, or as soon as
 * the delivery or the account check fails.
 */
async function stopJustAccepted(page: Page) {
  await expect(stopping(page)).toBeDisabled({ timeout: 10_000 });
  await expect(retryStop(page)).toHaveCount(0);
  await expect(checkStop(page)).toHaveCount(0);
}

/** The page shows that the server has just taken the command, and offers no recovery. */
export async function sent(page: Page, action: Action) {
  if (action === 'send') {
    await expect(page.locator('.message--user')).toHaveCount(1);
    await expect(page.locator('.message--user')).toContainText('Sent', { timeout: 10_000 });
    await expect(recoverMessage(page)).toHaveCount(0);
  } else await stopJustAccepted(page);
}

/**
 * The server holds exactly one command, and every request for it was identical.
 * Ending the response first gives a late duplicate time to arrive.
 */
export async function oneCommand(
  page: Page,
  fixture: ReplicaFixture,
  action: Action,
  posts: number,
) {
  await expect.poll(() => fixture.effects.size).toBe(1);
  if (action === 'send') {
    fixture.append({ type: 'turn_started', turn_sequence: 1 }, binding);
    fixture.append({ type: 'message', role: 'user', content: text });
    await expect(stop(page)).toBeVisible();
  }
  fixture.append({
    type: action === 'send' ? 'turn_completed' : 'turn_cancelled',
    turn_sequence: 1,
  });
  await expect(stop(page)).toHaveCount(0);
  await expect(stopping(page)).toHaveCount(0);
  expect(fixture.effects.size).toBe(1);
  expect(fixture.writes).toHaveLength(posts);
  const { path, key, body } = fixture.writes[0]!;
  for (const write of fixture.writes) expect(write).toMatchObject({ path, key, body });
  expect(fixture.errors).toEqual([]);
  expect(fixture.base.errors).toEqual([]);
  expect(fixture.base.boundary.errors).toEqual([]);
  expect(fixture.base.boundary.writes).toEqual([]);
}
