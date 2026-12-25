import { act } from '@testing-library/react';
import { afterEach, beforeEach, expect, it, vi } from 'vitest';
import { connectionClient, type ConnectionReport } from '../connections/client';
import { deferred } from '../data/testing/deferred.test-support';
import { sandboxFixture } from '../test/hierarchy';
import { refusal, VIEWER } from './live/inputService.fixture';
import { openStage, type Stage } from './live/inputSituations.fixture';

const text = 'Send after checking connections';
const report: ConnectionReport = {
  owner: VIEWER,
  ready: true,
  checked_at: '2026-11-20T00:00:00Z',
  services: [],
};

let stage: Stage | undefined;
beforeEach(() => sessionStorage.clear());
afterEach(() => {
  stage?.close();
  stage = undefined;
  vi.restoreAllMocks();
  vi.useRealTimers();
});

/** Send was pressed. The accounts are asked for first, because the Sandbox has to start. */
async function pressed() {
  let revision = 1;
  const sandbox = (status: 'paused' | 'failed') => ({ ...sandboxFixture(status), revision });
  const page = await openStage({
    before: ({ state }) => {
      state.sandbox = sandbox('paused');
    },
  });
  stage = page;
  const accounts = deferred<ConnectionReport>();
  vi.mocked(connectionClient.check).mockReturnValueOnce(accounts.promise);
  await page.send(text);
  expect(page.screen()).toMatchObject({ box: text, send: 'Send message (disabled)', messages: [] });
  expect(page.sent()).toEqual([]);
  return {
    page,
    async accountsAnswer() {
      await act(async () => accounts.resolve(report));
      await page.settle();
    },
    async sandboxBecomes(status: 'paused' | 'failed') {
      revision += 1;
      page.service.state.sandbox = sandbox(status);
      await page.wait(60_000);
    },
  };
}

it('keeps the text if the Sandbox fails before the message goes out', async () => {
  const { page, accountsAnswer, sandboxBecomes } = await pressed();
  await sandboxBecomes('failed');
  await accountsAnswer();
  expect(page.sent()).toEqual([]);
  expect(page.screen()).toMatchObject({ box: text, messages: [] });
  await sandboxBecomes('paused');
  expect(page.sent()).toEqual([]);
  expect(page.screen().send).toBe('Send message');
  await page.submit();
  expect(page.sent()).toEqual([`send "${text}", key-1`]);
  expect(page.screen().box).toBe('');
});

it.each([
  ['the person may not write any more', (page: Stage) => page.setAccess('checking')],
  ['another Agent is open', (page: Stage) => page.open('agt_2')],
])('sends nothing if the accounts answer when %s', async (_, happens) => {
  const { page, accountsAnswer } = await pressed();
  await happens(page);
  const before = page.screen();
  await accountsAnswer();
  expect(page.sent()).toEqual([]);
  expect(page.screen()).toEqual(before);
});

it('says that a message may have arrived, also if the Sandbox has failed meanwhile', async () => {
  const { page, accountsAnswer, sandboxBecomes } = await pressed();
  const heard = deferred<Response>();
  page.service.answers.push({ admitted: false, heard: heard.promise });
  await accountsAnswer();
  expect(page.sent()).toEqual([`send "${text}", key-1`]);
  await sandboxBecomes('failed');
  await act(async () => heard.resolve(refusal(503, 'response_unavailable')));
  await page.settle();
  expect(page.screen()).toMatchObject({
    box: '',
    messages: [expect.stringContaining(`${text}: Awaiting confirmation`)],
  });
  expect(page.sent()).toEqual([`send "${text}", key-1`, 'look up key-1']);
  expect(page.service.received()).toEqual([]);
});
