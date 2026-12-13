import { renderHook, waitFor } from '@testing-library/react';
import { beforeEach, expect, it, vi } from 'vitest';
import { useCommandReviews } from './commandReviews';
import { harness, json } from './controller.fixture';

beforeEach(() => sessionStorage.clear());

async function openReviews(changeAt?: number, legacy = false) {
  const h = harness();
  const session = (await h.client.agentTransport!.open('agt_1'))!;
  const calls: string[] = [];
  let checks = 0;
  h.currentUser.mockImplementation(async () => {
    calls.push('identity');
    return ++checks === changeAt ? 'bob' : 'alice';
  });
  h.fetch.mockImplementation(async (input) => {
    const url = new URL(String(input), 'https://fixture.invalid');
    expect(url.pathname).toBe('/api/v2/agents/agt_1/command-reviews');
    const index = Number(url.searchParams.get('after')) + 1;
    calls.push(`page ${index}`);
    if (legacy) return new Response(null, { status: 404 });
    return json({
      object: 'cma.agent.command_reviews',
      agent_id: 'agt_1',
      data: [
        {
          command_id: `cmd_${index}`,
          response_id: `resp_${index}`,
          status: 'in_progress',
          delivery: 'recovery_required',
          review_required: true,
        },
      ],
      next_after: index === 3 ? null : String(index),
    });
  });
  const changed = vi.fn();
  const hook = renderHook(() => useCommandReviews(session, undefined, changed, true));
  return { ...hook, changed, calls };
}

it('rechecks identity before enabling legacy review fallback', async () => {
  const { result, calls } = await openReviews(undefined, true);
  await waitFor(() => expect(result.current.current?.absent).toBe(true));
  expect(calls).toEqual(['identity', 'page 1', 'identity']);
});

it('checks identity exactly once between adjacent review pages and before publishing', async () => {
  const { result, calls, changed } = await openReviews();
  await waitFor(() => expect(result.current.current?.reviews).toHaveLength(3));
  expect(calls).toEqual([
    'identity',
    'page 1',
    'identity',
    'page 2',
    'identity',
    'page 3',
    'identity',
  ]);
  expect(changed).not.toHaveBeenCalled();
});

it.each([1, 2, 3, 4])('discards the entire review on account change at boundary %i', async (at) => {
  const { result, calls, changed } = await openReviews(at);
  await waitFor(() => expect(changed).toHaveBeenCalledOnce());
  expect(calls.filter((call) => call.startsWith('page'))).toHaveLength(at - 1);
  expect(result.current.current).toBeUndefined();
});
