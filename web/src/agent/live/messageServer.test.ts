import { createClient } from '@cma/client';
import { afterEach, describe, expect, it, vi } from 'vitest';
import { IdentityChangedError } from '../transport/identity';
import type { MessageRequest, OwnMessage } from './input';
import { FollowingRequestNotSentError } from './inputDelivery';
import { inputService, refusal } from './inputService.fixture';
import { interruption, messageServer } from './messageServer';

afterEach(() => void vi.restoreAllMocks());

const target = { responseId: 'resp_1', turn: 1 };
const notAdmitted = () => refusal(409, 'response_interrupt_not_admitted');

/** A response is running, and a message is on its way to interrupt it. */
function running() {
  const service = inputService();
  const { responsesV2 } = createClient({ fetch: service.fetch });
  const check = vi.fn(async () => {});
  const server = messageServer(responsesV2, 'agt_1', check);
  const first = service.admitElsewhere('First');
  service.start(first);
  const rekeyed = vi.fn<(request: MessageRequest) => Promise<string>>();
  rekeyed.mockResolvedValue('key-1-next');
  const send = (request: MessageRequest) => {
    const message: OwnMessage = {
      id: 'key-1',
      text: 'Do this',
      request,
      delivery: { phase: 'sending' },
    };
    return server.submit(message, rekeyed);
  };
  return {
    service,
    responsesV2,
    server,
    check,
    rekeyed,
    end: () => service.finish(first),
    interrupt: () => send({ kind: 'interrupt', ...target, revision: 10 }),
    send,
    sent: () =>
      service.requests
        .filter(({ request }) => request.startsWith('POST'))
        .map(({ request, key, body }) => [request.replace(/.*agents\/agt_1\//, ''), key, body]),
  };
}

describe('what a message asks for to stop a response', () => {
  it('names the turn and the revision of the Agent now', async () => {
    const { responsesV2 } = running();
    expect(await interruption(responsesV2, 'agt_1', target)).toEqual({
      kind: 'interrupt',
      ...target,
      revision: 10,
    });
  });

  it('is nothing if the response has ended, and then it follows that turn', async () => {
    const { responsesV2, end } = running();
    end();
    expect(await interruption(responsesV2, 'agt_1', target)).toEqual({
      kind: 'message',
      afterTurn: 1,
    });
  });

  it('is not known for another turn, or if the runtime cannot stop one', async () => {
    const { responsesV2 } = running();
    await expect(interruption(responsesV2, 'agt_1', { ...target, turn: 9 })).rejects.toThrow(
      'The response changed.',
    );
    const controls = await responsesV2.observeControls('agt_1', 'resp_1');
    vi.spyOn(responsesV2, 'observeControls').mockResolvedValue({
      ...controls,
      runtime_support: { ...controls.runtime_support, cancel: false },
    });
    await expect(interruption(responsesV2, 'agt_1', target)).rejects.toThrow(
      'This Agent can’t interrupt the current task.',
    );
  });
});

describe('a message that interrupts', () => {
  const body = { turn_sequence: 1, expected_agent_revision: 10, text: 'Do this' };

  it('names the command of the message and the one that stops the response', async () => {
    const page = running();
    expect(await page.interrupt()).toEqual({ commandId: 'cmd_2', controlId: expect.any(String) });
    expect(page.sent()).toEqual([['responses/resp_1/interrupt', 'key-1', body]]);
    expect(page.rekeyed).not.toHaveBeenCalled();
  });

  it('goes on under its next key if the Agent has only moved on', async () => {
    const page = running();
    page.service.state.interruptions.push({ admitted: false, heard: notAdmitted() });
    const controls = await page.responsesV2.observeControls('agt_1', 'resp_1');
    vi.spyOn(page.responsesV2, 'observeControls').mockResolvedValue({
      ...controls,
      agent_revision: 11,
    });
    await page.interrupt();
    expect(page.rekeyed.mock.calls).toEqual([[{ kind: 'interrupt', ...target, revision: 11 }]]);
    expect(page.sent()).toEqual([
      ['responses/resp_1/interrupt', 'key-1', body],
      ['responses/resp_1/interrupt', 'key-2', { ...body, expected_agent_revision: 11 }],
    ]);
    expect(page.check).toHaveBeenCalledOnce();
    expect(page.service.received()).toEqual(['First (running)', 'Do this (queued)']);
  });

  it('is an ordinary message after that turn if the response has ended', async () => {
    const page = running();
    page.end();
    expect(await page.interrupt()).toEqual({ commandId: 'cmd_2' });
    const request = { kind: 'message', afterTurn: 1 };
    expect(page.rekeyed.mock.calls).toEqual([[request]]);
    expect(page.sent().at(-1)).toEqual([
      'responses',
      'key-2',
      { input: 'Do this', stream: true, after_turn_sequence: 1 },
    ]);
  });

  it('asks a second time once only', async () => {
    const page = running();
    page.service.state.interruptions.push(
      { admitted: false, heard: notAdmitted() },
      { admitted: false, heard: notAdmitted() },
    );
    await expect(page.interrupt()).rejects.toMatchObject({
      code: 'response_interrupt_not_admitted',
    });
    expect(page.sent()).toHaveLength(2);
  });

  it.each([
    ['another answer', refusal(503, 'response_unavailable'), 'response_unavailable'],
    ['another refusal', refusal(422, 'capability_unsupported'), 'capability_unsupported'],
  ])('leaves %s to the page', async (_, heard, code) => {
    const page = running();
    page.service.state.interruptions.push({ admitted: false, heard });
    await expect(page.interrupt()).rejects.toMatchObject({ code });
    expect(page.sent()).toHaveLength(1);
  });

  it('sends nothing more if nobody can say how the response goes on', async () => {
    const page = running();
    page.service.state.interruptions.push({ admitted: false, heard: notAdmitted() });
    vi.spyOn(page.responsesV2, 'observeControls').mockRejectedValue(new TypeError('offline'));
    await expect(page.interrupt()).rejects.toThrow(FollowingRequestNotSentError);
    expect(page.sent()).toHaveLength(1);
    expect(page.rekeyed).not.toHaveBeenCalled();
  });

  it.each([
    ['the account cannot be read', new TypeError('offline'), FollowingRequestNotSentError],
    ['another account has signed in', new IdentityChangedError(), IdentityChangedError],
  ])('sends nothing more if %s before the second request', async (_, error, expected) => {
    const page = running();
    page.service.state.interruptions.push({ admitted: false, heard: notAdmitted() });
    page.check.mockRejectedValue(error);
    await expect(page.interrupt()).rejects.toThrow(expected);
    expect(page.sent()).toHaveLength(1);
    expect(page.rekeyed).not.toHaveBeenCalled();
  });
});

it('sends an answer to a question with the place of the question, and looks for the same body', async () => {
  const page = running();
  const answer = { turn_sequence: 3, answer_sequence: 5 };
  const request = { kind: 'answer', answer } as const;
  await page.send(request);
  const found = await page.server.find({
    id: 'key-1',
    text: 'Do this',
    request,
    delivery: { phase: 'checking' },
  });
  expect(found).toBe('cmd_2');
  const body = { input: 'Do this', stream: true, answer_context: answer };
  expect(page.sent()).toEqual([
    ['responses', 'key-1', body],
    ['responses/receipt', 'key-1', body],
  ]);
});
