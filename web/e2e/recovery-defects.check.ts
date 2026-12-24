import { expect } from '@playwright/test';
import { open } from './recovery-commands';
import { stop, test } from './recovery-project';

// A known product defect. The case fails today and turns red once the defect is fixed:
// remove its mark and move it to single-command.check.ts. A CI shard accepts no expected
// failure, so this file belongs to the local run of the suite only.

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
