import { expect, test } from '@playwright/test';
import { binding, cursor, LocalAgentV2 } from './agent-v2.fixture';

const reply = 'The saved conversation answer.';
const agent = 'agt_contract';
const readFailure = {
  error: {
    type: 'server_error',
    code: 'agent_read_unavailable',
    message: 'History is temporarily unavailable.',
    param: null,
  },
};

function gate() {
  let release!: () => void;
  const pending = new Promise<void>((resolve) => {
    release = resolve;
  });
  return { pending, release };
}

for (const width of [1440, 390, 320]) {
  for (const theme of ['light', 'dark'] as const) {
    test(`LOCAL conversation loading states keep the composer steady at ${width}px in ${theme}`, async ({
      page,
      baseURL,
    }, info) => {
      test.setTimeout(45_000);
      const fixture = new LocalAgentV2();
      const transcript = gate();
      const replay = gate();
      const at = fixture.started;
      const request = 'Read the saved notes.';
      let replayAvailable = false;
      const field = page.getByRole('textbox', { name: 'Message', exact: true });
      const loading = page.getByText('Loading messages…', { exact: true });
      const background = page.getByText('Loading more messages…', { exact: true });
      const saved = page.getByText(reply, { exact: true });
      const capture = async (name: string) =>
        info.attach(name, {
          body: await page.screenshot({ fullPage: true }),
          contentType: 'image/png',
        });
      try {
        await page.setViewportSize({
          width,
          height: width === 1440 ? 900 : width === 390 ? 844 : 568,
        });
        await page.emulateMedia({ reducedMotion: theme === 'dark' ? 'reduce' : 'no-preference' });
        await page.addInitScript(
          (appearance) => localStorage.setItem('cma:appearance', appearance),
          theme,
        );
        await fixture.route(page, baseURL!);
        fixture.append({ type: 'turn_started', turn_sequence: 1 });
        fixture.append({ type: 'message', role: 'user', content: request });
        fixture.append({ type: 'message', role: 'assistant', content: reply });
        fixture.append({ type: 'turn_completed', turn_sequence: 1 });
        await page.route(`**/api/v1/agents/${agent}/transcript*`, async (route) => {
          await transcript.pending;
          return route.fulfill({
            json: {
              agent_id: agent,
              through_seq: 4,
              turns: [
                {
                  turn_sequence: 1,
                  started_at: at,
                  owner_message: request,
                  agent_messages: [reply],
                  messages: [
                    { sequence: 2, role: 'user', content: request, appended_at: at },
                    { sequence: 3, role: 'assistant', content: reply, appended_at: at },
                  ],
                  outcome: { type: 'completed', at },
                },
              ],
            },
          });
        });
        await page.route(`**/api/v2/agents/${agent}/events/head*`, (route) =>
          route.fulfill({
            json: {
              object: 'cma.agent.event_head',
              schema_version: 1,
              agent_id: agent,
              incarnation: cursor(0).split('.')[1]!,
              through_cursor: cursor(4),
              active_turn: null,
            },
          }),
        );
        await page.route(`**/api/v2/agents/${agent}/events/snapshot?*`, async (route) => {
          await replay.pending;
          return replayAvailable
            ? route.fallback()
            : route.fulfill({ status: 503, json: readFailure });
        });
        await page.goto(`/agents/${agent}`);
        await expect(loading).toBeVisible();
        await expect(loading).toHaveAttribute('aria-live', 'polite');
        await expect(field).toBeEnabled();
        await field.fill('A draft while loading');
        const before = await field.boundingBox();
        await capture('empty-loading');
        transcript.release();
        await expect(saved).toBeVisible();
        await expect(loading).toHaveCount(0);
        await expect(background).toBeVisible();
        const strip = page.locator('[data-history-feedback]');
        await expect.poll(async () => (await strip.boundingBox())?.height).toBe(52);
        const scrollport = page.locator('.agent-surface__conversation');
        const savedBefore = await saved.boundingBox();
        const scrollBefore = await scrollport.evaluate((element) => element.scrollTop);
        await expect.poll(() => field.boundingBox()).toEqual(before);
        await capture('saved-messages-loading-activity');
        replay.release();
        const retry = page.getByRole('button', { name: 'Try again', exact: true });
        await expect(retry).toBeVisible({ timeout: 12_000 });
        await expect(page.getByText("Couldn't load more", { exact: true })).toBeVisible();
        await expect.poll(async () => (await retry.boundingBox())?.height).toBe(44);
        await expect.poll(() => saved.boundingBox()).toEqual(savedBefore);
        expect(await scrollport.evaluate((element) => element.scrollTop)).toBe(scrollBefore);
        await expect(saved).toBeVisible();
        await expect.poll(() => field.boundingBox()).toEqual(before);
        await capture('activity-unavailable');
        replayAvailable = true;
        if (width === 1440) await retry.click();
        else {
          await retry.focus();
          await page.keyboard.press(theme === 'light' ? 'Enter' : 'Space');
        }
        await expect(retry).toHaveCount(0);
        await expect(saved).toHaveCount(1);
        await expect.poll(() => saved.boundingBox()).toEqual(savedBefore);
        expect(await scrollport.evaluate((element) => element.scrollTop)).toBe(scrollBefore);
        await expect(field).toHaveValue('A draft while loading');
        expect(fixture.writes).toEqual([]);
        expect(fixture.boundary.writes).toEqual([]);
      } finally {
        transcript.release();
        replay.release();
        await fixture.close(page);
      }
    });
  }
}

for (const mode of ['Enter', 'Escape', 'manual'] as const) {
  test(`LOCAL ${mode} during history retry keeps the saved draft`, async ({ page, baseURL }) => {
    await page.setViewportSize({ width: 390, height: 844 });
    const fixture = new LocalAgentV2();
    const replay = gate();
    const running = mode === 'Escape';
    let attempts = 0;
    fixture.append({ type: 'turn_started', turn_sequence: 1 }, running ? binding : null);
    fixture.append({ type: 'message', role: 'assistant', content: 'A saved reply.' });
    if (!running) fixture.append({ type: 'turn_completed', turn_sequence: 1 });
    try {
      await fixture.route(page, baseURL!);
      await page.route(`**/api/v2/agents/${agent}/events/head*`, (route) =>
        route.fulfill({
          json: {
            object: 'cma.agent.event_head',
            schema_version: 1,
            agent_id: agent,
            incarnation: cursor(0).split('.')[1],
            through_cursor: cursor(fixture.items.length),
            active_turn: running ? fixture.items[0] : null,
          },
        }),
      );
      await page.route(`**/api/v2/agents/${agent}/events/snapshot?*`, async (route) => {
        if (++attempts <= 3)
          return route.fulfill({
            status: 503,
            headers: mode === 'manual' ? undefined : { 'Retry-After': '1' },
            json: readFailure,
          });
        await replay.pending;
        return route.fallback();
      });
      await page.goto(`/agents/${agent}`);
      const field = page.getByRole('textbox', { name: 'Message', exact: true });
      const draft = 'Keep this unsent draft.';
      await field.fill(draft);
      const retry = page.getByRole('button', { name: 'Try again', exact: true });
      await retry.focus({ timeout: 12_000 });
      await expect(retry).toBeFocused();
      const wasDisabled = await retry.isDisabled();
      await page.keyboard.press('Enter');
      if (mode !== 'manual') {
        expect(attempts).toBe(3);
        await expect(retry).toBeFocused();
      }
      await expect.poll(() => attempts, { timeout: 12_000 }).toBeGreaterThan(3);
      await expect(retry).toHaveCount(0);
      if (mode !== 'manual') await page.keyboard.press(mode);
      replay.release();
      await expect(page.getByText('Loading more messages…', { exact: true })).toHaveCount(0);
      await expect(field).toHaveValue(draft);
      expect(fixture.writes).toEqual([]);
      expect(fixture.boundary.writes).toEqual([]);
      expect(wasDisabled).toBe(mode !== 'manual');
      if (mode === 'manual') {
        await expect(field).toBeFocused();
      } else {
        await expect(page.getByRole('heading', { level: 1 })).toBeFocused();
        if (mode === 'Enter') {
          await field.click();
          await page.keyboard.press('Enter');
          await expect.poll(() => fixture.writes.map(({ body }) => body.input)).toEqual([draft]);
        }
      }
    } finally {
      replay.release();
      await fixture.close(page);
    }
  });
}

test.describe('touch history retry', () => {
  test.use({ viewport: { width: 390, height: 844 }, isMobile: true, hasTouch: true });

  for (const pinned of [true, false]) {
    test(`LOCAL history retry preserves the ${pinned ? 'bottom' : 'reading'} position`, async ({
      page,
      baseURL,
    }) => {
      const fixture = new LocalAgentV2();
      const replay = gate();
      const at = fixture.started;
      let recovered = false;
      const turns = Array.from({ length: 14 }, (_, index) => {
        const turn = fixture.items.length + 1;
        const question = `Review section ${index + 1}.`;
        const answer = `The links in section ${index + 1} are correct.`;
        fixture.append({ type: 'turn_started', turn_sequence: turn });
        fixture.append({ type: 'message', role: 'user', content: question });
        fixture.append({ type: 'message', role: 'assistant', content: answer });
        fixture.append({ type: 'turn_completed', turn_sequence: turn });
        return {
          turn_sequence: turn,
          started_at: at,
          owner_message: question,
          agent_messages: [answer],
          messages: [
            { sequence: turn + 1, role: 'user', content: question, appended_at: at },
            { sequence: turn + 2, role: 'assistant', content: answer, appended_at: at },
          ],
          outcome: { type: 'completed', at },
        };
      });
      const through = fixture.items.length;
      try {
        await fixture.route(page, baseURL!);
        await page.route(`**/api/v1/agents/${agent}/transcript*`, (route) =>
          route.fulfill({ json: { agent_id: agent, through_seq: through, turns } }),
        );
        await page.route(`**/api/v2/agents/${agent}/events/head*`, (route) =>
          route.fulfill({
            json: {
              object: 'cma.agent.event_head',
              schema_version: 1,
              agent_id: agent,
              incarnation: cursor(0).split('.')[1],
              through_cursor: cursor(through),
              active_turn: null,
            },
          }),
        );
        await page.route(`**/api/v2/agents/${agent}/events/snapshot?*`, async (route) => {
          await replay.pending;
          return recovered ? route.fallback() : route.fulfill({ status: 503, json: readFailure });
        });
        await page.goto(`/agents/${agent}`);
        const loading = page.getByText('Loading more messages…', { exact: true });
        await expect(loading).toBeVisible();
        const field = page.getByRole('textbox', { name: 'Message', exact: true });
        await field.fill('Keep this draft after retry.');
        const scrollport = page.locator('.agent-surface__conversation');
        const before = await scrollport.evaluate(async (view, pin) => {
          const end = view.scrollHeight - view.clientHeight;
          view.scrollTop = pin ? end : end / 2;
          await new Promise(requestAnimationFrame);
          await new Promise(requestAnimationFrame);
          return { top: view.scrollTop, end };
        }, pinned);
        expect(before.end).toBeGreaterThan(500);
        replay.release();
        const retry = page.getByRole('button', { name: 'Try again', exact: true });
        await expect(retry).toBeVisible({ timeout: 12_000 });
        recovered = true;
        // Touch WebKit can move native focus when the retry button is removed.
        await retry.tap();
        await expect(page.locator('[data-history-feedback] [role="status"]')).toHaveCount(0);
        const after = await scrollport.evaluate(async (view) => {
          await new Promise(requestAnimationFrame);
          await new Promise(requestAnimationFrame);
          return { top: view.scrollTop, end: view.scrollHeight - view.clientHeight };
        });
        expect(after).toEqual(before);
        if (pinned) {
          await expect(
            page.getByText(turns.at(-1)!.agent_messages[0]!, { exact: true }),
          ).toBeInViewport();
        }
        await expect(field).toHaveValue('Keep this draft after retry.');
        expect(fixture.writes).toEqual([]);
      } finally {
        replay.release();
        await fixture.close(page);
      }
    });
  }
});
