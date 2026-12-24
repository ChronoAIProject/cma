import { screen } from '@testing-library/react';
import { afterEach, beforeEach, expect, it, vi } from 'vitest';
import { commandStatus } from '../transport/controls.fixture';
import type { ReadService } from './readService.fixture';
import { openStage, type Stage } from './readSituations.fixture';

vi.setConfig({ testTimeout: 30_000 });
let stage: Stage | undefined;
beforeEach(() => sessionStorage.clear());
afterEach(() => {
  stage?.close();
  stage = undefined;
  vi.useRealTimers();
  vi.restoreAllMocks();
});

const json = (body: unknown) =>
  new Response(JSON.stringify(body), { headers: { 'content-type': 'application/json' } });
const conversation = (service: ReadService) =>
  service.turn('agt_1', 'First question', 'First answer');

/** A message from another page runs. */
async function elsewhere() {
  const page = await openStage({ before: conversation });
  await page.during(500);
  await page.does(() => page.service.startTurn('agt_1', 'Runs now'));
  return page;
}

/** A message of this page runs, and the server says so whenever it is asked. */
async function own() {
  const page = await openStage({ before: conversation });
  await page.during(500);
  const { service } = page;
  const turn = service.log('agt_1').items.length + 1;
  const running = commandStatus('resp_1', turn);
  service.next('command', ...Array.from({ length: 100 }, () => json(running)));
  service.next(
    'send',
    new Response(new ReadableStream(), {
      headers: {
        'content-type': 'text/event-stream',
        'x-cma-command-id': 'cmd_1',
        'x-cma-response-id': 'resp_1',
      },
    }),
  );
  await page.type('Runs now');
  await page.send();
  await page.does(() => {
    const binding = { response_id: 'resp_1', command_id: 'cmd_1', turn_sequence: turn };
    service.add('agt_1', { type: 'turn_started', turn_sequence: turn }, binding);
    service.add('agt_1', { type: 'message', role: 'user', content: 'Runs now' });
  });
  return page;
}

const kinds = {
  account: /^account$/,
  list: /\/queued-inputs$/,
  reviews: /\/command-reviews$/,
  status: /\/commands\//,
} as const;

/** What the page asked for in one minute, once all is quiet. */
async function oneMinute({ during, service }: Stage) {
  await during(3000);
  const from = service.asked.length;
  await during(60_000);
  const asked = service.asked.slice(from).map(({ text }) => text);
  const count = (kind: RegExp) => asked.filter((text) => kind.test(text)).length;
  const reviews = count(kinds.reviews);
  return {
    account: count(kinds.account),
    list: count(kinds.list),
    reviews,
    aboutMessages: reviews + count(kinds.status),
    all: asked.length,
  };
}

/**
 * The limits are what the page asked for before the messages got their own state. Then it asked for
 * the status of its message every ten seconds.
 */
it.each([
  {
    name: 'from another page',
    open: elsewhere,
    limits: { account: 14, list: 6, aboutMessages: 0, all: 23 },
    reviews: 0,
  },
  {
    // Without the reviews nobody would learn that the message needs a look while the reply runs.
    name: 'of this page',
    open: own,
    limits: { account: 20, list: 6, aboutMessages: 6, all: 35 },
    reviews: 2,
  },
])('a running message $name costs no more questions', async ({ open, limits, reviews }) => {
  stage = await open();
  expect(screen.getAllByText('Runs now')[0]).toBeVisible();
  const found = await oneMinute(stage);
  expect(found.reviews).toBeGreaterThanOrEqual(reviews);
  for (const [kind, limit] of Object.entries(limits))
    expect(found[kind as keyof typeof limits], kind).toBeLessThanOrEqual(limit);
});
