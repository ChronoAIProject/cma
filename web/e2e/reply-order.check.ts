import { expect, test, type Page } from '@playwright/test';
import { binding, LocalAgentV2 } from './agent-v2.fixture';
import { commandStatus } from './agent-v2-command.fixture';

const path = '/agents/agt_contract';
const firstInput = 'What has been submitted?';
const firstAnswer = 'The initial review was submitted.';
const nextInput = 'Show me the review summary.';
const nextAnswer = 'The review has two findings.';

async function rows(page: Page) {
  return page.locator('[data-message-key] .message__body').allTextContents();
}

async function record(page: Page, name: string, expected: string[]) {
  const observed = (await rows(page)).flatMap((row) =>
    expected.filter((text) => row.includes(text)),
  );
  await test.info().attach(name, {
    body: JSON.stringify(observed),
    contentType: 'application/json',
  });
  return observed;
}

async function capture(page: Page, name: string) {
  const folder = process.env.REPLY_ORDER_CAPTURES;
  if (folder) await page.screenshot({ path: `${folder}/${name}.png`, animations: 'disabled' });
}

async function replyHandoffGeometry(page: Page, oldText: string) {
  return page.evaluate(
    ({ oldText, nextInput }) => {
      const exactParagraph = (text: string) =>
        [...document.querySelectorAll('[data-message-key] p')].find(
          (paragraph) => paragraph.textContent === text,
        );
      const oldReply = exactParagraph(oldText);
      const input = exactParagraph(nextInput);
      const scroller = input?.closest('.agent-surface__conversation');
      if (!oldReply || !input || !scroller) throw new Error('Missing a visible handoff row');
      return {
        oldReply: oldReply.getBoundingClientRect().top,
        newInput: input.getBoundingClientRect().top,
        scrollTop: scroller.scrollTop,
      };
    },
    { oldText, nextInput },
  );
}

for (const theme of ['light', 'dark'] as const) {
  test(`text arrives before the recorded input (${theme})`, async ({ page, baseURL }) => {
    const fixture = new LocalAgentV2();
    try {
      await page.addInitScript((value) => localStorage.setItem('cma:appearance', value), theme);
      await fixture.route(page, baseURL!);
      await page.goto(path);
      await page.getByRole('textbox', { name: 'Message', exact: true }).fill(firstInput);
      await page.getByRole('button', { name: 'Send message', exact: true }).click();
      await expect(
        page.getByRole('article', { name: 'local-owner' }).getByText('Sent', { exact: true }),
      ).toBeVisible();
      await expect.poll(() => fixture.streams.size).toBeGreaterThan(0);

      fixture.append({ type: 'turn_started', turn_sequence: 1 }, binding);
      fixture.live('text_delta', firstAnswer);
      await expect(page.getByText(firstAnswer, { exact: true })).toBeVisible();
      await capture(page, `early-text-${theme}`);
      expect(await record(page, 'start → live text', [firstInput, firstAnswer])).toEqual([
        firstInput,
        firstAnswer,
      ]);

      const priorSnapshots = fixture.snapshots;
      await page.reload();
      await expect.poll(() => fixture.snapshots).toBeGreaterThan(priorSnapshots);
      await expect.poll(() => fixture.streams.size).toBeGreaterThan(0);
      await expect(page.getByText(firstInput, { exact: true })).toHaveCount(1);
      fixture.append({ type: 'message', role: 'user', content: firstInput });
      fixture.append({ type: 'message', role: 'assistant', content: firstAnswer });
      fixture.append({ type: 'turn_completed', turn_sequence: 1 });
      await expect(page.getByText(firstAnswer, { exact: true })).toBeVisible();
      await expect(
        page.getByRole('article', { name: 'local-owner' }).getByText('Sent', { exact: true }),
      ).toHaveCount(0);
      expect(await rows(page)).toEqual([
        expect.stringContaining(firstInput),
        expect.stringContaining(firstAnswer),
      ]);
      await page.reload();
      await expect(page.getByText(firstAnswer, { exact: true })).toBeVisible();
      expect(await rows(page)).toEqual([
        expect.stringContaining(firstInput),
        expect.stringContaining(firstAnswer),
      ]);
    } finally {
      await fixture.close(page);
    }
  });
}

for (const [theme, receivesLateText] of [
  ['light', true],
  ['light', false],
  ['dark', true],
  ['dark', false],
] as const) {
  test(`interrupt settles the previous reply before the replacement reply (${theme}, ${receivesLateText ? 'with' : 'without'} late text)`, async ({
    page,
    baseURL,
  }) => {
    const fixture = new LocalAgentV2();
    const lateText = receivesLateText ? ' Here is additional detail.' : '';
    const partialAnswer = firstAnswer + lateText;
    const captureSuffix = receivesLateText ? theme : `${theme}-no-late-text`;
    const status = commandStatus(fixture.started);
    const response = {
      ...status,
      receipt: { ...status.receipt, command_id: 'cmd_2', response_id: 'resp_2', agent_order: 2 },
      status: 'queued',
      turn_sequence: null,
      observed_cursor: null,
      delivery: null,
    };
    try {
      await page.addInitScript((value) => localStorage.setItem('cma:appearance', value), theme);
      fixture.append({ type: 'turn_started', turn_sequence: 1 }, binding);
      fixture.append({ type: 'message', role: 'user', content: firstInput });
      await fixture.route(page, baseURL!);
      await page.route('**/responses/resp_1/interrupt', (route) => {
        const request = route.request().postDataJSON();
        expect(request).toMatchObject({ text: nextInput, turn_sequence: 1 });
        return route.fulfill({
          status: 202,
          json: {
            object: 'cma.response.interruption',
            control: commandStatus(fixture.started, true),
            target: { response_id: 'resp_1', turn_sequence: 1 },
            expected_agent_revision: request.expected_agent_revision,
            response,
          },
        });
      });
      // The server knows the command from the moment it has accepted it, not only from its turn on.
      await page.route('**/api/v2/commands/cmd_2', (route) =>
        fixture.items.some((item) => item.response_binding?.command_id === 'cmd_2')
          ? route.fallback()
          : route.fulfill({ json: response }),
      );
      await page.goto(path);
      await expect.poll(() => fixture.streams.size).toBeGreaterThan(0);
      fixture.live('text_delta', firstAnswer);
      await expect(page.getByText(firstAnswer, { exact: true })).toBeVisible();
      await page.getByRole('button', { name: 'Steering mode: Queue' }).click();
      await page.getByRole('menuitemradio', { name: /Interrupt/ }).click();
      await page.getByRole('textbox', { name: 'Message', exact: true }).fill(nextInput);
      await page.getByRole('button', { name: 'Interrupt with message' }).click();
      await expect(
        page.getByRole('article', { name: 'local-owner' }).getByText('Sent', { exact: true }),
      ).toBeVisible();
      if (receivesLateText) fixture.live('text_delta', lateText);
      await expect(page.getByText(partialAnswer, { exact: true })).toBeVisible();
      await expect(page.getByText('Reply incomplete', { exact: true })).toHaveCount(0);
      const oldReply = page.getByRole('article', { name: 'Chrono Agent' }).filter({
        hasText: firstAnswer,
      });
      await expect(oldReply).toHaveAttribute('data-streaming', '');
      const pending = await replyHandoffGeometry(page, partialAnswer);
      await capture(page, `interrupt-pending-${captureSuffix}`);
      expect(
        await record(page, 'interrupt accepted → old live text', [
          firstInput,
          firstAnswer,
          nextInput,
        ]),
      ).toEqual([firstInput, firstAnswer, nextInput]);

      if (theme === 'dark' && receivesLateText) {
        fixture.append({ type: 'message', role: 'assistant', content: partialAnswer });
        const priorSnapshots = fixture.snapshots;
        await page.reload();
        await expect.poll(() => fixture.snapshots).toBeGreaterThan(priorSnapshots);
        await expect.poll(() => fixture.streams.size).toBeGreaterThan(0);
        await expect(page.getByText(partialAnswer, { exact: true })).toBeVisible();
        await expect(page.getByText(nextInput, { exact: true })).toHaveCount(1);
        expect(
          await record(page, 'reload while interruption is pending', [
            firstInput,
            firstAnswer,
            nextInput,
          ]),
        ).toEqual([firstInput, firstAnswer, nextInput]);
      }

      fixture.append({ type: 'turn_cancelled', turn_sequence: 1 });
      const turn = fixture.items.length + 1;
      fixture.append(
        { type: 'turn_started', turn_sequence: turn },
        { response_id: 'resp_2', command_id: 'cmd_2', turn_sequence: turn },
      );
      fixture.live('text_delta', nextAnswer, turn);
      await expect(page.getByText(nextAnswer, { exact: true })).toBeVisible();
      await capture(page, `interrupt-confirmed-${captureSuffix}`);
      await record(page, 'old cancelled → new start → new live text', [
        firstInput,
        firstAnswer,
        nextInput,
        nextAnswer,
      ]);
      const confirmed = await replyHandoffGeometry(page, partialAnswer);
      await test.info().attach('interruption confirmation geometry', {
        body: JSON.stringify({ pending, confirmed }),
        contentType: 'application/json',
      });
      expect.soft(confirmed).toEqual(pending);
      const mark = page.getByRole('status').filter({ hasText: /^Reply incomplete$/ });
      await expect(mark).toBeVisible();
      const markY = (await mark.boundingBox())?.y;
      expect(markY).toBeGreaterThan(confirmed.oldReply);
      expect(markY).toBeLessThan(confirmed.newInput);
      await expect(oldReply).not.toHaveAttribute('data-streaming', '');
      expect(await rows(page)).toEqual([
        expect.stringContaining(firstInput),
        expect.stringContaining(partialAnswer),
        expect.stringContaining(nextInput),
        expect.stringContaining(nextAnswer),
      ]);
      fixture.append({ type: 'message', role: 'user', content: nextInput });
      fixture.append({ type: 'message', role: 'assistant', content: nextAnswer });
      fixture.append({ type: 'turn_completed', turn_sequence: turn });
      await expect(page.getByText(nextAnswer, { exact: true })).toHaveCount(1);
      expect(
        await record(page, 'replacement recorded', [
          firstInput,
          firstAnswer,
          nextInput,
          nextAnswer,
        ]),
      ).toEqual([firstInput, firstAnswer, nextInput, nextAnswer]);
      if (theme === 'dark' && receivesLateText) {
        await page.reload();
        await expect(page.getByText(nextAnswer, { exact: true })).toBeVisible();
        await expect(mark).toBeVisible();
        expect(
          await record(page, 'reload after confirmed interruption and reply', [
            firstInput,
            firstAnswer,
            nextInput,
            nextAnswer,
          ]),
        ).toEqual([firstInput, firstAnswer, nextInput, nextAnswer]);
      }
    } finally {
      await fixture.close(page);
    }
  });
}

test('a follow-up after a finished turn stays above an early tool before and after reload', async ({
  page,
  baseURL,
}) => {
  const fixture = new LocalAgentV2();
  const tool = 'Read review notes';
  try {
    // The fixture's normal receipt owns the follow-up. Seed a separate earlier turn.
    fixture.append(
      { type: 'turn_started', turn_sequence: 1 },
      { response_id: 'resp_previous', command_id: 'cmd_previous', turn_sequence: 1 },
    );
    fixture.append({ type: 'message', role: 'user', content: firstInput });
    fixture.append({ type: 'message', role: 'assistant', content: firstAnswer });
    fixture.append({ type: 'turn_completed', turn_sequence: 1 });
    await fixture.route(page, baseURL!);
    await page.goto(path);
    await expect(page.getByText(firstAnswer, { exact: true })).toBeVisible();

    await page.getByRole('textbox', { name: 'Message', exact: true }).fill(nextInput);
    await page.getByRole('button', { name: 'Send message', exact: true }).click();
    await expect(
      page.getByRole('article', { name: 'local-owner' }).getByText('Sent', { exact: true }),
    ).toBeVisible();
    await expect.poll(() => fixture.streams.size).toBeGreaterThan(0);
    const turn = fixture.items.length + 1;
    fixture.append(
      { type: 'turn_started', turn_sequence: turn },
      { ...binding, turn_sequence: turn },
    );
    fixture.append({
      type: 'tool_started',
      call_id: 'read',
      title: tool,
      kind: 'read',
      status: 'running',
    });
    fixture.append({ type: 'tool_updated', call_id: 'read', status: 'completed', title: null });

    const input = page.getByText(nextInput, { exact: true });
    const toolRow = page.getByRole('article', { name: `Tool call: ${tool}`, exact: true });
    const toolSummary = page.getByRole('button', { name: /^Read 1 file\b/ });
    const assertOrder = async () => {
      await expect(input).toHaveCount(1);
      await expect(toolSummary).toBeVisible();
      const location = await toolSummary.evaluate((row, inputText) => {
        const inputRow = Array.from(document.querySelectorAll('[data-message-key]')).find(
          (candidate) => candidate.textContent?.includes(inputText),
        );
        return Boolean(
          inputRow && inputRow.compareDocumentPosition(row) & Node.DOCUMENT_POSITION_FOLLOWING,
        );
      }, nextInput);
      expect(location).toBe(true);
      if ((await toolSummary.getAttribute('aria-expanded')) === 'false') await toolSummary.click();
      await expect(toolRow).toBeVisible();
    };
    await assertOrder();
    const priorSnapshots = fixture.snapshots;
    await page.reload();
    await expect.poll(() => fixture.snapshots).toBeGreaterThan(priorSnapshots);
    await assertOrder();

    fixture.append({ type: 'message', role: 'user', content: nextInput });
    fixture.append({ type: 'message', role: 'assistant', content: nextAnswer });
    fixture.append({ type: 'turn_completed', turn_sequence: turn });
    await expect(page.getByText(nextAnswer, { exact: true })).toBeVisible();
    await assertOrder();
    await page.reload();
    await expect(page.getByText(nextAnswer, { exact: true })).toBeVisible();
    await assertOrder();
    expect(
      await record(page, 'finished turn → send → tool → recorded input → reload', [
        firstInput,
        firstAnswer,
        nextInput,
        nextAnswer,
      ]),
    ).toEqual([firstInput, firstAnswer, nextInput, nextAnswer]);
    expect(fixture.writes.map((write) => write.body.input)).toEqual([nextInput]);
    expect(fixture.errors).toEqual([]);
  } finally {
    await fixture.close(page);
  }
});

test('two tabs keep two quick identical messages attached to their own replies', async ({
  page,
  context,
  baseURL,
}) => {
  const fixture = new LocalAgentV2();
  const second = await context.newPage();
  const same = 'Summarize the review.';
  const queued = {
    ...commandStatus(fixture.started),
    receipt: {
      ...commandStatus(fixture.started).receipt,
      command_id: 'cmd_2',
      response_id: 'resp_2',
      agent_order: 2,
    },
    status: 'queued',
    turn_sequence: null,
    observed_cursor: null,
    delivery: null,
  };
  let waiting = false;
  try {
    await fixture.route(page, baseURL!);
    await fixture.route(second, baseURL!);
    for (const tab of [page, second]) {
      await tab.route('**/api/v2/agents/agt_contract/queued-inputs*', (route) =>
        route.fulfill({
          json: {
            object: 'cma.agent.queued_inputs',
            agent_id: 'agt_contract',
            data: waiting
              ? [{ response: queued, command_revision: 7, text: same, editable: true }]
              : [],
            next_after: null,
          },
        }),
      );
    }
    await second.goto(path);
    await page.bringToFront();
    await page.goto(path);
    await expect.poll(() => fixture.streams.size).toBe(2);

    const input = page.getByRole('textbox', { name: 'Message', exact: true });
    await input.fill(same);
    await page.getByRole('button', { name: 'Send message', exact: true }).click();
    await expect.poll(() => fixture.writes.length).toBe(1);
    fixture.append({ type: 'turn_started', turn_sequence: 1 }, binding);
    fixture.append({ type: 'message', role: 'user', content: same });
    fixture.live('text_delta', firstAnswer);
    await expect(page.getByText(firstAnswer, { exact: true })).toBeVisible();

    await page.route('**/api/v2/agents/agt_contract/responses', (route) => {
      expect(route.request().postDataJSON()).toMatchObject({ input: same });
      waiting = true;
      return route.fulfill({
        headers: {
          'content-type': 'text/event-stream',
          'x-cma-response-id': 'resp_2',
          'x-cma-command-id': 'cmd_2',
        },
        body: ': accepted\n\n',
      });
    });
    await page.route('**/api/v2/commands/cmd_2', (route) =>
      waiting ? route.fulfill({ json: queued }) : route.fallback(),
    );
    await input.fill(same);
    await page.getByRole('button', { name: 'Queue message', exact: true }).click();
    await expect(page.getByRole('article', { name: 'Queued message 1' })).toContainText(same);
    expect(await rows(page)).toEqual([
      expect.stringContaining(same),
      expect.stringContaining(firstAnswer),
    ]);

    fixture.append({ type: 'message', role: 'assistant', content: firstAnswer });
    fixture.append({ type: 'turn_completed', turn_sequence: 1 });
    const turn = fixture.items.length + 1;
    // The server writes the start and the end of the waiting in one step (`agent_io/binding.rs`).
    waiting = false;
    fixture.append(
      { type: 'turn_started', turn_sequence: turn },
      { command_id: 'cmd_2', response_id: 'resp_2', turn_sequence: turn },
    );
    fixture.live('text_delta', nextAnswer, turn);
    await expect(page.getByText(nextAnswer, { exact: true })).toBeVisible();
    const transcript = [
      expect.stringContaining(same),
      expect.stringContaining(firstAnswer),
      expect.stringContaining(same),
      expect.stringContaining(nextAnswer),
    ];
    await expect.poll(() => rows(page)).toEqual(transcript);
    fixture.append({ type: 'message', role: 'user', content: same });
    fixture.append({ type: 'message', role: 'assistant', content: nextAnswer });
    fixture.append({ type: 'turn_completed', turn_sequence: turn });
    for (const tab of [page, second]) {
      await expect.poll(() => rows(tab)).toEqual(transcript);
      await expect(tab.getByRole('article', { name: 'Queued message 1' })).toHaveCount(0);
      await tab.reload();
      await expect.poll(() => rows(tab)).toEqual(transcript);
    }
    await test.info().attach('two identical sends → separate bound replies → both tabs replay', {
      body: JSON.stringify(await rows(second)),
      contentType: 'application/json',
    });
    expect(fixture.errors).toEqual([]);
  } finally {
    await second.close();
    await fixture.close(page);
  }
});
