import { screen } from '@testing-library/react';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { refuse, type Read, type ReadService } from './readService.fixture';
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

const conversation = (service: ReadService) =>
  service.turn('agt_1', 'First question', 'First answer');
const withWaiting = (service: ReadService) => {
  conversation(service);
  service.state.waiting = [
    { number: 1, text: 'Waits first' },
    { number: 2, text: 'Waits second' },
  ];
  service.state.reviews = [3];
};
const aboutMessages = /queued-inputs|command-reviews|\/receipt|\/commands\//;

/** What was asked before the first text of the conversation was on the screen, and when that was. */
async function firstText({ during, service }: Stage, asked = 0) {
  const from = Date.now();
  const lines = await during(500);
  const line = lines.find((text) => /shows \|.*person: First question/.test(text));
  if (line === undefined) throw new Error(`No text of the conversation: ${lines.join('\n')}`);
  const time = Number.parseInt(line);
  const before = service.asked.slice(asked).filter(({ at }) => at < from + time);
  return { time, before: before.map(({ text }) => text) };
}
/** Sends a message with this answer and opens the page again. */
async function withOwn(answer: 'lost' | Response) {
  const page = await openStage({ before: conversation });
  await page.during(500);
  page.service.next('send', answer);
  await page.type('My message');
  await page.send();
  await page.during(3000);
  const asked = page.service.asked.length;
  await page.reload();
  return { page, asked };
}
const accepted = () =>
  new Response(new ReadableStream(), {
    headers: {
      'content-type': 'text/event-stream',
      'x-cma-command-id': 'cmd_1',
      'x-cma-response-id': 'resp_1',
    },
  });

/**
 * Each question about a message costs a check of the account, and the first text would have to wait
 * for it. `time` and `requests` are those of the page before the messages got their own state.
 */
describe('the first text of a conversation does not wait for the messages', () => {
  it.each([
    {
      name: 'that wait or need a look, in a new tab',
      open: async () => ({ page: await openStage({ before: withWaiting }), asked: 0 }),
      time: 60,
      requests: 14,
      shows: ['Waits first', 'Waits second'],
    },
    {
      name: 'that wait or need a look, after a page load',
      open: async () => {
        const page = await openStage({ before: withWaiting });
        await page.during(500);
        const asked = page.service.asked.length;
        await page.reload();
        return { page, asked };
      },
      time: 60,
      requests: 13,
      shows: ['Waits first', 'Waits second'],
    },
    {
      name: 'of this tab without an answer',
      open: () => withOwn('lost'),
      time: 60,
      requests: 13,
      shows: ['My message', 'Awaiting confirmation'],
    },
    {
      name: 'of this tab that the server has',
      open: () => withOwn(accepted()),
      time: 60,
      requests: 13,
      shows: ['My message'],
    },
  ])('$name', async ({ open, time, requests, shows }) => {
    const { page, asked } = await open();
    stage = page;
    const found = await firstText(page, asked);
    expect(found.before.filter((request) => aboutMessages.test(request))).toEqual([]);
    expect(found.time).toBeLessThanOrEqual(time);
    expect(found.before.length).toBeLessThanOrEqual(requests);
    await page.during(5000);
    for (const text of shows) expect(screen.getByText(text)).toBeVisible();
  });
});

describe('what waits is shown', () => {
  const open = async (reads: readonly Read[], answer: () => Response | Promise<Response>) => {
    stage = await openStage({
      before: (service) => {
        withWaiting(service);
        for (const read of reads)
          service.next(read, ...Array.from({ length: 50 }, async () => answer()));
      },
    });
    const from = Date.now();
    const lines = await stage.during(60_000);
    const list = stage.service.asked.find(({ text }) => text.includes('queued-inputs'));
    const text = lines.find((line) => line.includes('person: First question'));
    const failed = lines.find((line) => line.includes('Earlier activity could not be loaded.'));
    expect(screen.getByText('Waits first')).toBeVisible();
    expect(screen.getByText('Waits second')).toBeVisible();
    return { list: list!.at - from, text: at(text), failed: at(failed) };
  };
  const at = (line = '') => Number.parseInt(line);
  const refused = () => refuse(503, 'agent_read_unavailable');
  const silent = () => new Promise<Response>(() => {});

  // Neither says where the stream goes on, so the stream cannot bring what waits either.
  it.each([
    ['refuses', refused],
    ['never answers', silent],
  ])(
    'right after the first text if the server %s when it is asked for the activity and the position',
    async (_, answer) => {
      const { list, text, failed } = await open(['events', 'head'], answer);
      expect(list).toBeGreaterThanOrEqual(text);
      // Its own check of the account and nothing else comes before it.
      expect(list).toBeLessThanOrEqual(text + 10);
      expect(failed).toBeGreaterThanOrEqual(list);
    },
  );

  it('at the end of the load if no text can be read', async () => {
    const { list, text, failed } = await open(['transcript', 'events', 'head'], refused);
    expect(text).toBeNaN();
    expect(list).toBeGreaterThanOrEqual(failed);
    expect(list).toBeLessThanOrEqual(failed + 20);
  });
});
