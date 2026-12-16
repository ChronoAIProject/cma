import { expect, test } from '@playwright/test';
import { binding, cursor, LocalAgentV2 } from './agent-v2.fixture';

test('a restored send stays before the next turn while earlier history is still loading', async ({
  page,
  baseURL,
}, info) => {
  const fixture = new LocalAgentV2();
  const path = '/agents/agt_contract';
  const first = 'Restore this earlier question.';
  const next = 'Open the replacement question.';
  const answer = 'This is the replacement reply.';
  let releaseHistory = () => {};
  const historyPending = new Promise<void>((resolve) => {
    releaseHistory = resolve;
  });
  let historyHeld = false;
  try {
    await fixture.route(page, baseURL!);
    await page.goto(path);
    await page.getByRole('textbox', { name: 'Message', exact: true }).fill(first);
    await page.getByRole('button', { name: 'Send message', exact: true }).click();
    const transcript = page.locator('[data-message-key]');
    await expect(transcript.filter({ hasText: first })).toContainText('Sent');
    await expect.poll(() => fixture.streams.size).toBe(1);
    fixture.append({ type: 'turn_started', turn_sequence: 1 }, binding);
    await expect(page.getByRole('button', { name: 'Stop response', exact: true })).toBeEnabled();

    await page.route('**/api/v2/agents/agt_contract/events/head', (route) =>
      route.fulfill({
        json: {
          object: 'cma.agent.event_head',
          schema_version: 1,
          agent_id: 'agt_contract',
          incarnation: 'a'.repeat(64),
          through_cursor: cursor(1),
          active_turn: fixture.items[0],
        },
      }),
    );
    await page.route('**/api/v2/agents/agt_contract/events/snapshot**', async (route) => {
      historyHeld = true;
      await historyPending;
      await route.fallback();
    });

    await page.reload();
    await expect.poll(() => historyHeld).toBe(true);
    await expect(transcript.filter({ hasText: first })).toContainText('Sent');
    await expect.poll(() => fixture.streams.size).toBe(1);
    fixture.append({ type: 'turn_cancelled', turn_sequence: 1 });
    fixture.append(
      { type: 'turn_started', turn_sequence: 3 },
      { command_id: 'cmd_3', response_id: 'resp_3', turn_sequence: 3 },
    );
    fixture.append({ type: 'message', role: 'user', content: next });
    fixture.append({ type: 'message', role: 'assistant', content: answer });

    const expected = [
      expect.stringContaining(first),
      expect.stringContaining(next),
      expect.stringContaining(answer),
    ];
    await expect.poll(() => transcript.allTextContents()).toEqual(expected);
    await info.attach('reply order during held history', {
      body: JSON.stringify(await transcript.allTextContents()),
      contentType: 'application/json',
    });
    fixture.append({ type: 'turn_completed', turn_sequence: 3 });
    releaseHistory();
    await expect.poll(() => transcript.allTextContents()).toEqual(expected);
    expect(fixture.writes).toHaveLength(1);
    expect(fixture.errors).toEqual([]);
  } finally {
    releaseHistory();
    await fixture.close(page);
  }
});
