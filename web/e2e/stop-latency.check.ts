import { test, expect } from '@playwright/test';
import { writeFile } from 'node:fs/promises';
import { LocalAgentV2, binding } from './agent-v2.fixture';

test('LOCAL Stop passes fresh identity barriers while a background identity read is held', async ({
  page,
  baseURL,
}, info) => {
  const fixture = new LocalAgentV2();
  fixture.append({ type: 'turn_started', turn_sequence: 1 }, binding);
  const baseline = process.env.CMA_STOP_BASELINE === '1';
  let release!: () => void;
  let blocked!: () => void;
  const held = new Promise<void>((resolve) => {
    release = resolve;
  });
  const started = new Promise<void>((resolve) => {
    blocked = resolve;
  });
  let intercept = true;
  let released = false;
  let releaseTimer: ReturnType<typeof setTimeout> | undefined;
  const marks: Record<string, number> = {};
  let identities = 0;
  let heldIdentities = 0;
  const readTerminalMarks = () =>
    page.evaluate(() =>
      performance
        .getEntriesByType('mark')
        .filter((entry) => entry.name.startsWith('cma-terminal:'))
        .map((entry) => ({ stage: entry.name, atMs: entry.startTime })),
    );
  const reconnect = async () => {
    await expect.poll(() => fixture.streams.size).toBe(1);
    const [previous] = fixture.streams;
    fixture.endTails();
    await expect.poll(() => [...fixture.streams].some((stream) => stream !== previous)).toBe(true);
  };
  try {
    await fixture.route(page, baseURL!);
    await page.goto('/agents/agt_contract');
    const stop = page.getByRole('button', { name: 'Stop response', exact: true });
    await expect(stop).toBeEnabled();
    await expect(page.locator('.agent-surface__history-notice')).toHaveCount(0);
    if (!baseline) {
      await reconnect();
      expect(await readTerminalMarks()).toEqual([]);
    }
    await page.route('**/auth/session', async (route) => {
      identities += 1;
      if (intercept) {
        heldIdentities += 1;
        marks.backgroundStarted = performance.now();
        blocked();
        await held;
      }
      await route.fallback();
    });
    // Reopening the event stream checks the account through the gate that all
    // background reads share. Hold that check: Stop has to pass without it.
    fixture.endTails();
    await started;
    intercept = false;
    const receipt = page.waitForResponse(
      (response) =>
        response.request().method() === 'POST' &&
        new URL(response.url()).pathname.endsWith('/controls'),
    );
    marks.clickInvoked = performance.now();
    if (baseline)
      releaseTimer = setTimeout(() => {
        released = true;
        marks.backgroundReleased = performance.now();
        release();
      }, 1000);
    await stop.click();
    marks.clickReturned = performance.now();
    const accepted = await receipt;
    marks.receiptHeaders = performance.now();
    await accepted.finished();
    marks.receiptBody = performance.now();
    expect(accepted.status()).toBe(202);
    expect(released).toBe(baseline);
    expect(fixture.writes).toHaveLength(1);
    expect(fixture.writes[0]!.body.command).toEqual({ type: 'cancel' });
    // A delivered control still needs the original turn's durable terminal.
    const pendingStop = page.getByRole('button', { name: 'Stopping response', exact: true });
    const stopping = page.getByRole('status').filter({ hasText: /^Stopping…$/ });
    await expect(pendingStop).toBeDisabled();
    await expect(stopping).toBeVisible();
    if (!released) {
      released = true;
      marks.backgroundReleased = performance.now();
      release();
    }
    // The stream is back and the turn is still active.
    await expect(
      page.getByRole('region', { name: 'What the agent is working through' }),
    ).toBeVisible();
    await expect(pendingStop).toBeDisabled();
    await expect(stopping).toBeVisible();
    if (!baseline) {
      expect(await readTerminalMarks()).toEqual([]);
      await page.evaluate(() => Object.assign(window, { __CMA_TERMINAL_OBSERVATION__: true }));
      await pendingStop.evaluate((button) => {
        const monitor = new MutationObserver(() => {
          if (button.isConnected) return;
          monitor.disconnect();
          performance.mark('cma-terminal:ui_observed');
          requestAnimationFrame(() =>
            requestAnimationFrame(() => {
              performance.mark('cma-terminal:ui_painted');
            }),
          );
        });
        monitor.observe(document.body, { childList: true, subtree: true });
      });
    }
    fixture.append({ type: 'turn_cancelled', turn_sequence: 1 });
    await expect(pendingStop).toHaveCount(0);
    marks.syntheticTerminalReflected = performance.now();
    if (!baseline) {
      await reconnect();
      await expect
        .poll(async () => (await readTerminalMarks()).map(({ stage }) => stage))
        .toEqual(
          expect.arrayContaining([
            'cma-terminal:terminal_frame_received',
            'cma-terminal:terminal_cursor_confirmed',
            'cma-terminal:terminal_applied',
            'cma-terminal:ui_observed',
            'cma-terminal:ui_painted',
            'cma-terminal:replay_wait',
          ]),
        );
    }
    const terminalMarks = await readTerminalMarks();
    if (!baseline) {
      await page.evaluate(() => Object.assign(window, { __CMA_TERMINAL_OBSERVATION__: false }));
      await reconnect();
      expect(await readTerminalMarks()).toEqual(terminalMarks);
    }
    expect(fixture.errors).toEqual([]);
    expect(fixture.boundary.errors).toEqual([]);
    await writeFile(
      info.outputPath('timings.json'),
      JSON.stringify(
        {
          source: process.env.CMA_STOP_SOURCE ?? 'unspecified',
          environment:
            'compiled loopback; held background identity; synthetic terminal after receipt; not production',
          baseline,
          marks,
          terminalMarks,
          clickTo202Ms: marks.receiptHeaders! - marks.clickInvoked!,
          identityRequests: identities,
          heldIdentityRequests: heldIdentities,
          controlPosts: fixture.writes.length,
          backgroundReleasedBefore202: baseline,
        },
        null,
        2,
      ),
    );
  } finally {
    clearTimeout(releaseTimer);
    release();
    await fixture.close(page);
  }
});
