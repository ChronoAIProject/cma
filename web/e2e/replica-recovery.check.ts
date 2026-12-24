import { expect } from '@playwright/test';
import { writeFile } from 'node:fs/promises';
import { binding } from './agent-v2.fixture';
import { ReplicaFixture, cursor } from './replica-recovery.fixture';
import { input, recoverMessage, retryStop, send, stop, stopping, test } from './recovery-project';

const provenance = {
  source: process.env.CMA_RECOVERY_SOURCE ?? 'unspecified',
  scope:
    'compiled Chrome, two loopback HTTP ingresses sharing a synthetic ledger; not real Mongo, multi-pod or production qualification',
};
function clean(fixture: ReplicaFixture) {
  expect(fixture.errors).toEqual([]);
  expect(fixture.base.errors).toEqual([]);
  expect(fixture.base.boundary.errors).toEqual([]);
  expect(fixture.base.boundary.unexpected).toEqual([]);
  expect(fixture.base.boundary.writes).toEqual([]);
}

test('serving artifact binds activation to immutable build input', async ({
  request,
  automatic,
}) => {
  const identity = await (await request.get('/build-info.json')).json();
  const recovery = await (await request.get('/recovery-info.json')).json();
  expect(recovery).toEqual({
    ...identity,
    replicaRecoveryEnabled: automatic,
    inputRefusalRecoveryEnabled: false,
  });
  if (process.env.CMA_RECOVERY_SOURCE)
    expect(identity.revision).toBe(process.env.CMA_RECOVERY_SOURCE);
});

for (const { refusal, cut } of [
  { refusal: undefined, cut: 'frame' },
  { refusal: 429, cut: 'frame' },
  { refusal: 503, cut: 'frame' },
  { refusal: undefined, cut: 'comment' },
] as const) {
  test(`LOCAL stream mid-${cut} loss refusal ${refusal ?? 'none'}`, async ({
    page,
    baseURL,
  }, info) => {
    const fixture = new ReplicaFixture();
    fixture.append({ type: 'turn_started', turn_sequence: 1 }, binding);
    fixture.append({ type: 'message', role: 'user', content: 'Retained request' });
    try {
      await fixture.route(page, baseURL!);
      await page.goto('/agents/agt_contract');
      await expect(stop(page)).toBeEnabled();
      await expect.poll(() => fixture.streams.size).toBe(1);
      await expect(page.locator('.message--user')).toContainText('Retained request');
      if (refusal !== undefined) fixture.tailRefusals.push(refusal);
      await fixture.cutMidFrame(cut);
      fixture.append({ type: 'message', role: 'assistant', content: 'Final durable message' });
      fixture.append({ type: 'turn_completed', turn_sequence: 1 });
      await expect(page.locator('.message--assistant')).toContainText([
        'Recovered complete message',
        'Final durable message',
      ]);
      await expect(stop(page)).toHaveCount(0);
      const recoveredAt = performance.now();
      expect(recoveredAt - fixture.faultAt).toBeLessThan(10_000);
      expect(fixture.reads[0]!.after).toBe(cursor(2));
      for (const read of fixture.reads.slice(1)) {
        expect(read.ingress).toBe(1);
        expect(read.after).toBe(cursor(2));
      }
      if (refusal !== undefined) {
        const refused = fixture.reads.findIndex((read) => read.status === refusal);
        expect(refused).toBeGreaterThan(0);
        expect(fixture.reads[refused + 1]!.at - fixture.reads[refused]!.at).toBeGreaterThanOrEqual(
          1000,
        );
      }
      await expect(page.locator('.message--user')).toHaveCount(1);
      await expect(page.locator('.message__delivery')).toHaveCount(0);
      await expect(page.getByText('Disposable live fragment', { exact: true })).toHaveCount(0);
      // A second connection starts from the terminal cursor, not live fragment progress.
      for (const stream of fixture.streams) stream.destroy();
      await expect.poll(() => fixture.reads.at(-1)?.after).toBe(cursor(5));
      await expect(page.locator('.message--assistant')).toHaveCount(2);
      await expect(stop(page)).toHaveCount(0);
      clean(fixture);
      await writeFile(
        info.outputPath('recovery.json'),
        JSON.stringify(
          {
            ...provenance,
            sample: info.repeatEachIndex + 1,
            refusal: refusal ?? null,
            cut,
            recoveryMs: recoveredAt - fixture.faultAt,
            completeDurableEvents: 5,
            userEchoes: 1,
            assistantMessages: 2,
            duplicates: 0,
            reads: fixture.reads.map(({ ingress, after, at, status }) => ({
              ingress,
              afterSequence: Number(after?.split('.').at(-1)),
              sinceFaultMs: at - fixture.faultAt,
              status,
            })),
          },
          null,
          2,
        ),
      );
    } finally {
      await fixture.close(page);
    }
  });
}
for (const { action, lookup } of [
  { action: 'send', lookup: true },
  { action: 'cancel', lookup: true },
  // A server without the receipt lookup recovers the Stop by repeating the exact request.
  { action: 'cancel', lookup: false },
] as const) {
  const name = action === 'send' ? 'send' : `cancel ${lookup ? 'with' : 'without'} receipt lookup`;
  test(`LOCAL lost ${name} admission receipt`, async ({ page, baseURL, automatic }, info) => {
    const fixture = new ReplicaFixture();
    const recover = action === 'send' ? recoverMessage(page) : retryStop(page);
    fixture.lose = action;
    fixture.controlLookupAvailable = lookup;
    if (action === 'send') fixture.revealInputReceipt = automatic;
    if (action === 'cancel') fixture.append({ type: 'turn_started', turn_sequence: 1 }, binding);
    try {
      await fixture.route(page, baseURL!);
      // An OFF bundle must ignore every browser-supplied activation lookalike.
      await page.addInitScript(() => {
        localStorage.setItem('CHRONO_WEB_REPLICA_RECOVERY_ENABLED', 'true');
        sessionStorage.setItem('CHRONO_WEB_REPLICA_RECOVERY_ENABLED', 'true');
      });
      await page.goto('/agents/agt_contract?CHRONO_WEB_REPLICA_RECOVERY_ENABLED=true');
      await expect(input(page)).toBeVisible();
      await expect.poll(() => fixture.streams.size).toBe(1);
      if (action === 'send') {
        await input(page).fill('Retained exact input');
        await send(page).click();
      } else await stop(page).click();
      if (!automatic) {
        await expect(recover).toBeEnabled();
        expect(fixture.writes).toHaveLength(1);
        expect(fixture.controlLookups).toEqual([]);
        fixture.revealInputReceipt = true;
        await recover.click();
      }
      // The receipt answers for the original request, or the exact request is repeated.
      const recoveries = action === 'send' ? fixture.receiptReads : fixture.controlLookups;
      const posts = lookup ? 1 : 2;
      await expect.poll(() => recoveries.length).toBeGreaterThanOrEqual(1);
      await expect.poll(() => fixture.writes.length).toBe(posts);
      if (action === 'send') await expect(page.locator('.message--user')).toContainText('Sent');
      else await expect(stopping(page)).toBeDisabled();
      await expect(recover).toHaveCount(0);
      const recoveredAt = performance.now();
      expect(recoveredAt - fixture.faultAt).toBeLessThan(10_000);
      expect(fixture.writes).toHaveLength(posts);
      const [first, repeated] = fixture.writes;
      expect(first!.ingress).toBe(0);
      const { key, body } = first!;
      expect(recoveries.at(-1)).toMatchObject({
        path: `${first!.path}/${action === 'send' ? 'receipt' : 'lookup'}`,
        key,
        body,
        ingress: 1,
      });
      if (repeated) expect(repeated).toMatchObject({ path: first!.path, key, body, ingress: 1 });
      expect(fixture.effects.size).toBe(1);
      if (action === 'send') {
        fixture.append({ type: 'turn_started', turn_sequence: 1 }, binding);
        fixture.append({ type: 'message', role: 'user', content: 'Retained exact input' });
        await expect(page.locator('.message--user')).toHaveCount(1);
        await expect(stop(page)).toBeVisible();
      }
      // A recovered Stop is accepted, not finished: only the recorded end takes the button away.
      else await expect(stopping(page)).toBeDisabled();
      fixture.append({
        type: action === 'send' ? 'turn_completed' : 'turn_cancelled',
        turn_sequence: 1,
      });
      await expect(stop(page)).toHaveCount(0);
      await expect(stopping(page)).toHaveCount(0);
      expect(fixture.effects.size).toBe(1);
      expect(fixture.writes).toHaveLength(posts);
      clean(fixture);
      await writeFile(
        info.outputPath('recovery.json'),
        JSON.stringify(
          {
            ...provenance,
            sample: info.repeatEachIndex + 1,
            action,
            lookup,
            recoveryMs: recoveredAt - fixture.faultAt,
            automatic,
            posts: fixture.writes.length,
            receiptReads: recoveries.length,
            effects: fixture.effects.size,
            durableTerminalConfirmed: true,
          },
          null,
          2,
        ),
      );
    } finally {
      await fixture.close(page);
    }
  });
}
