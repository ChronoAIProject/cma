import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { createReadRuntime } from '../../data/readRuntime';
import { harness, json, queuedPage } from './controller.fixture';
import { IdentityChangedError } from './identity';
import { responsesConnection } from './responsesConnection';

beforeEach(() => sessionStorage.clear());
afterEach(() => vi.restoreAllMocks());

const review = (index: number) => ({
  command_id: `cmd_${index}`,
  response_id: `resp_${index}`,
  status: 'in_progress',
  delivery: 'recovery_required',
  review_required: true,
});

/** Three pages of reviews. The account of the tab is another one from check number `changeAt` on. */
async function open(changeAt = Infinity) {
  const h = harness();
  const session = (await h.client.agentTransport!.open('agt_1'))!;
  const calls: string[] = [];
  let checks = 0;
  h.currentUser.mockImplementation(async () => {
    calls.push('account');
    checks += 1;
    return checks < changeAt ? 'alice' : 'bob';
  });
  const list = vi.fn(async () => json(queuedPage('Then the tests')));
  const reviews = vi.fn(async (index: number) =>
    json({
      object: 'cma.agent.command_reviews',
      agent_id: 'agt_1',
      data: [review(index)],
      next_after: index === 3 ? null : String(index),
    }),
  );
  h.fetch.mockImplementation(async (input) => {
    const url = new URL(String(input), 'https://fixture.invalid');
    if (url.pathname === '/api/v2/agents/agt_1/queued-inputs') {
      calls.push('list');
      return list();
    }
    expect(url.pathname).toBe('/api/v2/agents/agt_1/command-reviews');
    const index = Number(url.searchParams.get('after')) + 1;
    calls.push(`page ${index}`);
    return reviews(index);
  });
  const { queue } = responsesConnection(h.client, createReadRuntime(), session);
  const { signal } = new AbortController();
  return {
    session,
    currentUser: h.currentUser,
    calls,
    list,
    reviews,
    readList: () => queue!.list(signal),
    readReviews: () => queue!.reviews(signal),
  };
}

describe('the list of what waits', () => {
  it('names each message, its revision and whether it can still be changed', async () => {
    const h = await open();
    const [item] = queuedPage('Then the tests').data;
    const { response } = item!;
    const second = {
      ...item,
      editable: false,
      text: 'And the notes',
      command_revision: 3,
      response: {
        ...response,
        receipt: {
          ...response.receipt,
          command_id: 'cmd_2',
          response_id: 'resp_2',
          agent_order: 2,
        },
      },
    };
    h.list.mockResolvedValueOnce(json({ ...queuedPage(), data: [item, second] }));
    const rows = await h.readList();
    expect(JSON.parse(JSON.stringify(rows))).toEqual([
      {
        commandId: response.receipt.command_id,
        responseId: 'resp_1',
        revision: 7,
        text: 'Then the tests',
      },
      {
        commandId: 'cmd_2',
        responseId: 'resp_2',
        revision: 3,
        text: 'And the notes',
        locked: true,
      },
    ]);
    expect(h.calls).toEqual(['account', 'list', 'account']);
  });

  it.each([1, 2])('gives nothing away if check %i finds another account', async (changeAt) => {
    const h = await open(changeAt);
    await expect(h.readList()).rejects.toThrow(IdentityChangedError);
    expect(h.list).toHaveBeenCalledTimes(changeAt - 1);
  });
});

describe('messages that need a look', () => {
  it('reads every page with one check of the account between two of them', async () => {
    const h = await open();
    await expect(h.readReviews()).resolves.toEqual(['cmd_1', 'cmd_2', 'cmd_3']);
    expect(h.calls).toEqual([
      'account',
      'page 1',
      'account',
      'page 2',
      'account',
      'page 3',
      'account',
    ]);
  });

  it.each([1, 2, 3, 4])('gives nothing away if check %i finds another account', async (at) => {
    const h = await open(at);
    await expect(h.readReviews()).rejects.toThrow(IdentityChangedError);
    expect(h.reviews).toHaveBeenCalledTimes(at - 1);
  });

  it('has none if the server is older than this question', async () => {
    const h = await open();
    h.reviews.mockResolvedValueOnce(new Response(null, { status: 404 }));
    await expect(h.readReviews()).resolves.toEqual([]);
    expect(h.calls).toEqual(['account', 'page 1', 'account']);
  });

  it('tells a refusal from an older server', async () => {
    const h = await open();
    const error = { type: 'invalid_request_error', code: 'not_found', message: 'No', param: null };
    h.reviews.mockResolvedValueOnce(json({ error }, 404));
    await expect(h.readReviews()).rejects.toMatchObject({ status: 404 });
  });
});

it('holds up no check of the account that the conversation needs', async () => {
  const h = await open();
  h.currentUser.mockClear().mockReturnValueOnce(new Promise(() => {}));
  void h.readList();
  await vi.waitFor(() => expect(h.currentUser).toHaveBeenCalledOnce());
  await h.session.authorize();
  expect(h.currentUser).toHaveBeenCalledTimes(2);
  expect(h.list).not.toHaveBeenCalled();
});
