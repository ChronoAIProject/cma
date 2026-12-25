import { test, expect, type Page } from '@playwright/test';
import { binding, LocalAgentV2 } from './agent-v2.fixture';
import { commandStatus } from './agent-v2-command.fixture';

const original = 'Compare the two estimates';
const commandPath = '/api/v2/commands/cmd_1';

test('LOCAL: interrupt handoff never presents the replacement as a queued draft', async ({
  page,
  baseURL,
}) => {
  const fixture = new LocalAgentV2();
  const text = 'Use the revised estimate';
  const current = commandStatus(fixture.started);
  const receipt = {
    ...current.receipt,
    command_id: 'cmd_next',
    response_id: 'resp_next',
    agent_order: 2,
  };
  const response = {
    ...current,
    receipt,
    status: 'queued',
    turn_sequence: null,
    observed_cursor: null,
    delivery: null,
  };
  const target = { response_id: 'resp_1', turn_sequence: 1 };
  let requests = 0;
  let discovered = false;
  try {
    fixture.append({ type: 'turn_started', turn_sequence: 1 }, binding);
    await fixture.route(page, baseURL!);
    await page.route('**/responses/resp_1/interrupt', (route) => {
      requests++;
      const body = route.request().postDataJSON();
      expect(body).toMatchObject({ text, turn_sequence: 1 });
      return route.fulfill({
        status: 202,
        json: {
          object: 'cma.response.interruption',
          target,
          control: commandStatus(fixture.started, true),
          expected_agent_revision: body.expected_agent_revision,
          response,
        },
      });
    });
    await page.route('**/api/v2/commands/cmd_next', (route) => route.fulfill({ json: response }));
    await page.route('**/api/v2/agents/agt_contract/queued-inputs*', (route) => {
      if (!requests) return route.fallback();
      discovered = true;
      return route.fulfill({
        json: {
          object: 'cma.agent.queued_inputs',
          agent_id: 'agt_contract',
          data: [{ response, command_revision: 7, text, editable: true }],
          next_after: null,
        },
      });
    });
    await page.goto('/agents/agt_contract');
    await page.getByRole('button', { name: 'Steering mode: Queue' }).click();
    await page.getByRole('menuitemradio', { name: /Interrupt/ }).click();
    await page.getByRole('textbox', { name: 'Message' }).fill(text);
    const flashes = await page.evaluateHandle(() => {
      const found = new Set<string>();
      new MutationObserver((changes) => {
        for (const change of changes) {
          for (const node of change.addedNodes) {
            const match = /Queued\s*·|Try stopping again|Awaiting confirmation/.exec(
              node.textContent ?? '',
            );
            if (match) found.add(match[0]);
          }
        }
      }).observe(document.body, { childList: true, subtree: true });
      return found;
    });
    await page.getByRole('button', { name: 'Interrupt with message' }).click();
    await expect.poll(() => discovered).toBe(true);
    await expect(
      page.locator('[data-agent-toolbar]').getByText('Stopping', { exact: true }),
    ).toBeVisible();
    await expect(page.getByRole('status').filter({ hasText: /^Stopping…$/ })).toBeVisible();
    await expect(page.getByText(text, { exact: true })).toHaveCount(1);
    await expect(page.getByRole('button', { name: 'Remove queued message 1' })).toHaveCount(0);
    expect(await flashes.evaluate((found) => [...found])).toEqual([]);
    expect(requests).toBe(1);
    expect(fixture.errors).toEqual([]);
  } finally {
    await fixture.close(page);
  }
});

async function queueAndFail(page: Page, fixture: LocalAgentV2, delivered: boolean) {
  fixture.queued.enabled = true;
  fixture.append(
    { type: 'turn_started', turn_sequence: 1 },
    { response_id: 'resp_active', command_id: 'cmd_active', turn_sequence: 1 },
  );
  await page.goto('/agents/agt_contract');
  await page.getByRole('textbox', { name: 'Message', exact: true }).fill(original);
  await page.getByRole('button', { name: 'Queue message', exact: true }).click();
  const row = page.getByRole('article', { name: 'Queued message 1', exact: true });
  await expect(row.getByText(original)).toBeVisible();

  fixture.queued.enabled = false;
  const turn = fixture.items.length + 2;
  await page.route('**' + commandPath, (route) =>
    route.fulfill({
      json: {
        ...commandStatus(fixture.started),
        status: 'failed',
        failure: 'execution_failed',
        delivery: delivered ? 'execution_observed' : null,
        turn_sequence: delivered ? turn : null,
        observed_cursor: delivered ? turn : null,
      },
    }),
  );
  const checked = page.waitForResponse('**' + commandPath);
  fixture.append({ type: 'turn_completed', turn_sequence: 1 });
  if (delivered) {
    fixture.append(
      { type: 'turn_started', turn_sequence: turn },
      { ...binding, turn_sequence: turn },
    );
    fixture.append({ type: 'message', role: 'user', content: original });
    fixture.append({
      type: 'turn_failed',
      turn_sequence: turn,
      failure: { class: 'insufficient_credits', detail: 'Synthetic provider detail' },
    });
  }
  await (await checked).finished();
  await expect(row).toHaveCount(0);
}

test('LOCAL: a queued billing failure stays in the transcript across follow-up and reload', async ({
  page,
  baseURL,
}) => {
  const fixture = new LocalAgentV2();
  const followUp = 'Use the revised estimates';
  const reply = 'The updated total is lower.';
  const checkTranscript = async () => {
    await expect(page.getByRole('heading', { name: 'Out of model credits' })).toBeVisible();
    await expect(page.getByRole('region', { name: 'Message status' })).toHaveCount(0);
    await expect(page.getByRole('article', { name: 'Previously submitted message' })).toHaveCount(
      0,
    );
    await expect(page.getByText(/Message failed|Synthetic provider detail/)).toHaveCount(0);
    await expect(page.getByText(original, { exact: true })).toHaveCount(1);
  };
  try {
    await fixture.route(page, baseURL!);
    await queueAndFail(page, fixture, true);
    await checkTranscript();
    const next = {
      response_id: 'resp_2',
      command_id: 'cmd_2',
      turn_sequence: fixture.items.length + 1,
    };
    const endpoint = '/api/v2/agents/agt_contract/responses';
    // The server names a command only after it has recorded it, so its status is never unknown.
    await page.route('**/api/v2/commands/' + next.command_id, (route) => {
      if (fixture.items.some((item) => item.response_binding?.command_id === next.command_id))
        return route.fallback();
      const status = commandStatus(fixture.started);
      return route.fulfill({
        json: {
          ...status,
          receipt: {
            ...status.receipt,
            command_id: next.command_id,
            response_id: next.response_id,
          },
          status: 'queued',
          turn_sequence: null,
          observed_cursor: null,
          delivery: null,
        },
      });
    });
    await page.route('**' + endpoint, (route) => {
      const request = route.request();
      fixture.writes.push({
        path: endpoint,
        key: request.headers()['idempotency-key'],
        body: request.postDataJSON(),
      });
      return route.fulfill({
        headers: {
          'content-type': 'text/event-stream',
          'x-cma-response-id': next.response_id,
          'x-cma-command-id': next.command_id,
        },
        body: ': accepted\n\n',
      });
    });
    await page.getByRole('textbox', { name: 'Message', exact: true }).fill(followUp);
    await page.getByRole('button', { name: 'Send message', exact: true }).click();
    await expect.poll(() => fixture.writes.length).toBe(2);
    fixture.append({ type: 'turn_started', turn_sequence: next.turn_sequence }, next);
    fixture.append({ type: 'message', role: 'user', content: followUp });
    fixture.append({ type: 'message', role: 'assistant', content: reply });
    fixture.append({ type: 'turn_completed', turn_sequence: next.turn_sequence });
    await expect(page.getByText(reply, { exact: true })).toBeVisible();
    await checkTranscript();

    const snapshotsBeforeReload = fixture.snapshots;
    await page.reload();
    await expect.poll(() => fixture.snapshots).toBeGreaterThan(snapshotsBeforeReload);
    await expect(page.getByText(reply, { exact: true })).toBeVisible();
    await expect(page.getByText(followUp, { exact: true })).toHaveCount(1);
    await checkTranscript();
    expect(fixture.writes.map((write) => write.body.input)).toEqual([original, followUp]);
    expect(fixture.errors).toEqual([]);
    expect(fixture.boundary.unexpected).toEqual([]);
  } finally {
    await fixture.close(page);
  }
});

test('LOCAL: dismissing a failed message notice with no matching turn is local', async ({
  page,
  baseURL,
}) => {
  const fixture = new LocalAgentV2();
  try {
    await fixture.route(page, baseURL!);
    await queueAndFail(page, fixture, false);
    const notice = page.getByRole('region', { name: 'Message status', exact: true });
    const field = page.getByRole('textbox', { name: 'Message', exact: true });
    await expect(notice.getByText(original, { exact: true })).toBeVisible();
    await field.fill('Keep this draft');
    const changes: string[] = [];
    page.on('request', (request) => {
      if (!['GET', 'HEAD', 'OPTIONS'].includes(request.method())) changes.push(request.method());
    });
    await notice.getByRole('button', { name: 'Dismiss', exact: true }).click();
    await expect(notice).toHaveCount(0);
    await expect(field).toHaveValue('Keep this draft');
    expect(changes).toEqual([]);
    expect(fixture.writes.map((write) => write.body.input)).toEqual([original]);
    expect(fixture.receiptReads).toEqual([]);
    expect(fixture.errors).toEqual([]);
    expect(fixture.boundary.unexpected).toEqual([]);
  } finally {
    await fixture.close(page);
  }
});

for (const outcome of ['delivered', 'cancelled'] as const) {
  test(`LOCAL: server resolves a queued ${outcome} message after switching input mode`, async ({
    page,
    baseURL,
  }) => {
    const fixture = new LocalAgentV2();
    fixture.queued.enabled = true;
    fixture.queued.conflict = true;
    let confirmed = false;
    const input = 'Check whether the build is still running';
    fixture.append(
      { type: 'turn_started', turn_sequence: 1 },
      { response_id: 'resp_active', command_id: 'cmd_active', turn_sequence: 1 },
    );
    try {
      await page.clock.install();
      await fixture.route(page, baseURL!);
      await page.route('**/api/v2/agents/agt_contract/queued-inputs*', (route) => {
        if (!confirmed) return route.fallback();
        if (outcome === 'cancelled')
          return route.fulfill({
            status: 503,
            json: {
              error: {
                type: 'server_error',
                code: 'unavailable',
                message: 'Queue unavailable',
                param: null,
              },
            },
          });
        return route.fulfill({
          json: {
            object: 'cma.agent.queued_inputs',
            agent_id: 'agt_contract',
            data: [],
            next_after: null,
          },
        });
      });
      await page.route('**/api/v2/commands/cmd_1', (route) =>
        confirmed && outcome === 'cancelled'
          ? route.fulfill({
              json: {
                ...commandStatus(fixture.started),
                status: 'cancelled',
                turn_sequence: null,
                observed_cursor: null,
                delivery: null,
              },
            })
          : route.fallback(),
      );
      await page.goto('/agents/agt_contract');
      const composer = page.getByRole('textbox', { name: 'Message', exact: true });
      await composer.fill(input);
      await page.getByRole('button', { name: 'Queue message', exact: true }).click();
      const row = page.getByRole('article', { name: 'Queued message 1', exact: true });
      await expect(row.getByText(input)).toBeVisible();

      await page.getByRole('button', { name: 'Steering mode: Queue', exact: true }).click();
      await page.getByRole('menuitemradio', { name: /Interrupt/ }).click();
      await expect(page.getByRole('button', { name: 'Steering mode: Interrupt' })).toBeVisible();
      await expect(row.getByText(input)).toBeVisible();
      await row.getByRole('button', { name: 'Remove queued message 1' }).click();
      const recover = page.getByRole('button', { name: 'Retry removal', exact: true });
      await expect(recover).toBeEnabled();
      await composer.fill('Keep the draft');

      await page.clock.pauseAt(await page.evaluate(() => Date.now() + 1_000));
      confirmed = true;
      if (outcome === 'delivered') {
        fixture.append({ type: 'turn_completed', turn_sequence: 1 });
        const turnSequence = fixture.items.length + 1;
        fixture.append(
          { type: 'turn_started', turn_sequence: turnSequence },
          { ...binding, turn_sequence: turnSequence },
        );
        fixture.append({ type: 'message', role: 'user', content: input });
        fixture.append({ type: 'message', role: 'assistant', content: 'The build finished.' });
        await page.clock.runFor(12_000);
        await expect(page.getByText('The build finished.', { exact: true })).toBeVisible();
        await expect(recover).toHaveCount(0);
      } else {
        // The next command poll is scheduled after the async read settles.
        await expect
          .poll(
            async () => {
              await page.clock.runFor(1_000);
              return recover.count();
            },
            { intervals: [100] },
          )
          .toBe(0);
      }
      await expect(row).toHaveCount(0);
      await page.clock.resume();
      await expect(composer).toHaveValue('Keep the draft');
      await expect(page.getByRole('button', { name: 'Steering mode: Interrupt' })).toBeVisible();
      if (outcome === 'delivered') {
        await expect(page.getByText(input, { exact: true })).toHaveCount(1);
      } else {
        await expect(page.getByText(/Cancelled messages|Message was cancelled/)).toHaveCount(0);
        await expect(page.getByText(input, { exact: true })).toHaveCount(0);
      }
      expect(fixture.writes.filter(({ path }) => path.endsWith('/responses'))).toHaveLength(1);
      expect(
        fixture.writes.filter(({ path }) => path.endsWith('/queued-cancellation')),
      ).toHaveLength(1);
      expect(fixture.errors).toEqual([]);
    } finally {
      await fixture.close(page);
    }
  });
}

for (const width of [1440, 390]) {
  test(`LOCAL: a queued message stays in the queue during reload at ${width}px`, async ({
    page,
    baseURL,
  }, info) => {
    const fixture = new LocalAgentV2();
    fixture.queued.enabled = true;
    const queuedText = 'Check the two sample totals';
    const active = { response_id: 'resp_active', command_id: 'cmd_active', turn_sequence: 1 };
    fixture.append({ type: 'turn_started', turn_sequence: 1 }, active);
    let releaseList!: () => void;
    const heldList = new Promise<void>((resolve) => {
      releaseList = resolve;
    });
    let reloading = false;
    let listRequested = false;
    const queued = page.getByRole('article', { name: 'Queued message 1', exact: true });
    const sent = page.getByText('Sent', { exact: true });
    try {
      await page.setViewportSize({ width, height: width === 1440 ? 900 : 844 });
      await page.emulateMedia({ reducedMotion: 'reduce' });
      await fixture.route(page, baseURL!);
      await page.route('**/api/v2/agents/agt_contract/queued-inputs*', async (route) => {
        if (reloading) {
          listRequested = true;
          await heldList;
        }
        await route.fallback();
      });
      await page.goto('/agents/agt_contract');
      await page.getByRole('textbox', { name: 'Message', exact: true }).fill(queuedText);
      await page.getByRole('button', { name: 'Queue message', exact: true }).click();
      await expect(queued.getByText(queuedText, { exact: true })).toBeVisible();
      await expect(queued.getByRole('button', { name: 'Remove queued message 1' })).toBeEnabled();
      expect(fixture.writes).toHaveLength(1);
      await page.addInitScript((text) => {
        const sentBeforeTurn: string[] = [];
        new MutationObserver(() => {
          for (const bubble of document.querySelectorAll('.message--user')) {
            if (
              bubble.textContent?.includes(text) &&
              bubble.querySelector('.message__delivery')?.textContent === 'Sent'
            )
              sentBeforeTurn.push('Sent');
          }
        }).observe(document, { childList: true, subtree: true });
        Object.assign(window, { sentBeforeTurn });
      }, queuedText);
      reloading = true;
      await page.reload();
      await expect.poll(() => listRequested).toBe(true);
      await expect(sent).toHaveCount(0, { timeout: 1500 });
      await expect(queued.getByText(queuedText, { exact: true })).toBeVisible({ timeout: 1500 });
      // The request names the revision that this tab saved, so the server refuses an old one.
      await expect(queued.getByRole('button', { name: 'Remove queued message 1' })).toBeEnabled();
      await expect(page.getByText('Checking status', { exact: true })).toHaveCount(0);

      const heldRow = await queued.elementHandle();
      const heldPosition = await queued.boundingBox();
      for (const theme of ['light', 'dark']) {
        await page.evaluate(
          (dark) => document.body.toggleAttribute('data-ds-dark-theme', dark),
          theme === 'dark',
        );
        await page.screenshot({ path: info.outputPath(`queue-reload-${width}-${theme}.png`) });
      }

      releaseList();
      await expect(queued.getByRole('button', { name: 'Remove queued message 1' })).toBeEnabled();
      expect(await heldRow!.evaluate((row) => row.isConnected)).toBe(true);
      expect(await queued.boundingBox()).toEqual(heldPosition);
      await expect(queued.getByText(queuedText, { exact: true })).toBeVisible();
      await expect(sent).toHaveCount(0);
      await expect(page.getByText(queuedText, { exact: true })).toHaveCount(1);
      const flashes = await page.evaluate(() => Reflect.get(window, 'sentBeforeTurn'));
      expect(flashes).toEqual([]);

      fixture.queued.enabled = false;
      fixture.append({ type: 'turn_completed', turn_sequence: 1 });
      const turnSequence = fixture.items.length + 1;
      fixture.append(
        { type: 'turn_started', turn_sequence: turnSequence },
        { ...binding, turn_sequence: turnSequence },
      );
      fixture.append({ type: 'message', role: 'user', content: queuedText });
      await expect(queued).toHaveCount(0);
      await expect(page.getByText(queuedText, { exact: true })).toBeVisible();
      await expect(page.getByText(queuedText, { exact: true })).toHaveCount(1);
      expect(fixture.writes).toHaveLength(1);
      expect(fixture.receiptReads).toEqual([]);
      expect(fixture.errors).toEqual([]);
    } finally {
      releaseList();
      await fixture.close(page);
    }
  });
}
