import { expect, test, type Page } from '@playwright/test';
import { LocalStartup, localTime } from './agent-startup-fixtures';
import { binding, LocalAgentV2 } from './agent-v2.fixture';
import { emulateHidden, heldResponse } from './fe-auth-reads.fixture';

const answer = 'END OF MESSAGE';
const draft = 'Keep this unfinished draft.';
const reply = Array.from({ length: 34 }, (_, index) => `Line ${index} check conversation height.`)
  .concat(answer)
  .join('\n\n');
const settledEvents = [
  { seq: 1, appended_at: localTime, kind: { type: 'turn_started', turn_sequence: 1 } },
  { seq: 2, appended_at: localTime, kind: { type: 'owner_message', content: 'Review this.' } },
  { seq: 3, appended_at: localTime, kind: { type: 'agent_message', content: reply } },
  { seq: 4, appended_at: localTime, kind: { type: 'turn_completed', turn_sequence: 1 } },
];

async function nextPaint(page: Page) {
  await page.evaluate(
    () => new Promise((resolve) => requestAnimationFrame(() => requestAnimationFrame(resolve))),
  );
}

for (const width of [1440, 390]) {
  for (const theme of ['light', 'dark']) {
    test(`LOCAL foreground return keeps conversation geometry at ${width}px in ${theme}`, async ({
      page,
      baseURL,
    }, info) => {
      const fixture = new LocalStartup();
      fixture.events = settledEvents;
      const account = { started: heldResponse(), release: heldResponse() };
      const proof = { started: heldResponse(), release: heldResponse() };
      const last = page.getByText(answer, { exact: true });
      const composer = page.getByRole('textbox', { name: 'Message', exact: true });
      const send = page.getByRole('button', { name: 'Send message', exact: true });
      const files = page.getByRole('button', { name: 'Show Agent files', exact: true });
      const ring = page.getByRole('button', { name: /^Context usage:/ });
      const focus = () =>
        composer.evaluate((node) => ({
          active: node === document.activeElement,
          visible: node.matches(':focus-visible'),
        }));
      const capture = async (stage: string) => {
        await nextPaint(page);
        const box = await last.boundingBox();
        if (!box) throw new Error('The last line is missing');
        await page.screenshot({ path: info.outputPath(`${stage}.png`) });
        return box.y;
      };
      try {
        await page.setViewportSize({ width, height: width === 1440 ? 900 : 844 });
        await page.emulateMedia({ reducedMotion: 'reduce' });
        await page.addInitScript(
          (appearance) => localStorage.setItem('cma:appearance', appearance),
          theme,
        );
        await fixture.route(page, baseURL!);
        await page.goto('/agents/agt_contract');
        await composer.fill(draft);
        await expect(last).toBeInViewport();
        await expect(send).toBeEnabled();
        await expect(files).toBeEnabled();
        await expect(ring).toBeVisible();
        await page.evaluate(() => document.fonts.ready.then(() => undefined));
        const beforeFocus = await focus();
        const before = await capture('before');

        for (const [pattern, gate] of [
          ['**/auth/session', account],
          ['**/api/v1/resource-access/agent/agt_contract', proof],
        ] as const) {
          await page.route(
            pattern,
            async (route) => {
              gate.started.release();
              await gate.release.ready;
              await route.fallback();
            },
            { times: 1 },
          );
        }
        await emulateHidden(page, true);
        await emulateHidden(page, false);
        await account.started.ready;
        const duringAccount = await capture('checking-account');
        expect(await focus()).toEqual(beforeFocus);
        await expect.soft(send).toBeDisabled();
        await expect.soft(files).toBeDisabled();
        await expect.soft(ring).toBeVisible();
        await expect
          .soft(page.getByText(/Checking Agent access|Loading Agent settings/))
          .toHaveCount(0, { timeout: 300 });
        await composer.press('Enter');
        await expect(composer).toHaveValue(draft);
        expect(fixture.writes).toEqual([]);

        account.release.release();
        await proof.started.ready;
        const duringAccess = await capture('checking-access');
        await expect.soft(send).toBeDisabled();
        expect(fixture.writes).toEqual([]);

        proof.release.release();
        await expect(send).toBeEnabled();
        await expect(files).toBeEnabled();
        await expect(composer).toHaveValue(draft);
        const after = await capture('after');
        await info.attach('last-line-y', {
          body: JSON.stringify({ before, duringAccount, duringAccess, after }),
          contentType: 'application/json',
        });
        expect([duringAccount, duringAccess, after]).toEqual([before, before, before]);
        expect(fixture.writes).toEqual([]);
      } finally {
        account.release.release();
        proof.release.release();
      }
    });
  }
}

test('LOCAL foreground return during a response preserves the visible answer and holds Stop', async ({
  page,
  baseURL,
}) => {
  const fixture = new LocalAgentV2();
  const account = { started: heldResponse(), release: heldResponse() };
  const partial = 'The first part of the answer is ready.';
  const stop = page.getByRole('button', { name: 'Stop response', exact: true });
  fixture.append({ type: 'turn_started', turn_sequence: 1 }, binding);
  fixture.append({ type: 'message', role: 'user', content: 'Explain the result.' });
  try {
    await fixture.route(page, baseURL!);
    await page.goto('/agents/agt_contract');
    await expect.poll(() => fixture.streams.size).toBe(1);
    fixture.live('text_delta', partial);
    const answerText = page.getByText(partial, { exact: true });
    await expect(answerText).toBeVisible();
    await expect(stop).toBeEnabled();
    const before = await answerText.boundingBox();
    await page.route(
      '**/auth/session',
      async (route) => {
        account.started.release();
        await account.release.ready;
        await route.fallback();
      },
      { times: 1 },
    );
    await emulateHidden(page, true);
    await emulateHidden(page, false);
    await account.started.ready;
    await expect(stop).toBeDisabled();
    expect(await answerText.boundingBox()).toEqual(before);
    await expect(page.getByText(/Checking Agent access|Loading Agent settings/)).toHaveCount(0);
    expect(fixture.writes).toEqual([]);
    account.release.release();
    await expect(stop).toBeEnabled();
    await expect(answerText).toBeVisible();
    expect(fixture.writes).toEqual([]);
  } finally {
    account.release.release();
    await fixture.close(page);
  }
});
