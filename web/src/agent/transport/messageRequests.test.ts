import { ApiError, TransportError } from '@cma/client';
import { describe, expect, it, vi } from 'vitest';
import type { AgentLiveEvent } from '../../api/types';
import type { OwnMessage } from '../live/input';
import { MessageNotStartedError } from '../live/inputDelivery';
import type { AgentV2Session } from './client';
import { aguiMessages, responsesMessages } from './messageRequests';

const answer = { turn_sequence: 3, answer_sequence: 5 };
const message = (request: OwnMessage['request'] = { kind: 'message' }): OwnMessage => ({
  id: 'key-1',
  text: 'Hello',
  request,
  delivery: { phase: 'sending' },
});
const event = (type: string, runId = '7', threadId = 'agt_1') =>
  ({ type, runId, threadId }) as AgentLiveEvent;

function older() {
  let onEvent!: (event: AgentLiveEvent) => void;
  let end!: (error?: unknown) => void;
  let sent!: { readonly body: unknown; readonly key?: string; readonly signal: AbortSignal };
  const runAgent = vi.fn((body: unknown, options: Record<string, unknown>) => {
    onEvent = options.onEvent as typeof onEvent;
    const signal = options.signal as AbortSignal;
    sent = { body, key: options.idempotencyKey as string, signal };
    return new Promise<void>((resolve, reject) => {
      end = (error) => (error === undefined ? resolve() : reject(error));
      signal.addEventListener('abort', () => reject(signal.reason), { once: true });
    });
  });
  const findOlderInput = vi.fn<AgentV2Session['findOlderInput']>();
  const over = new AbortController();
  const reading = { read: vi.fn(), end: vi.fn(), signal: over.signal };
  const page = new AbortController();
  const requests = aguiMessages(
    { runAgent } as unknown as Parameters<typeof aguiMessages>[0],
    { findOlderInput, journal: { agentId: 'agt_1' } } as unknown as AgentV2Session,
    { answer: () => reading, signal: page.signal },
  );
  return {
    ...{ requests, runAgent, findOlderInput, reading, page, over },
    event: (next: AgentLiveEvent) => onEvent(next),
    end: (error?: unknown) => end(error),
    sent: () => sent,
    submit: (request?: OwnMessage['request']) => requests.submit(message(request), async () => ''),
  };
}

describe('a message in the older protocol', () => {
  it('is accepted with the first event, which names its turn, and goes on with its answer', async () => {
    const page = older();
    const submitted = page.submit();
    expect(page.sent()).toMatchObject({
      key: 'key-1',
      body: { threadId: 'agt_1', runId: 'key-1', messages: [{ role: 'user', content: 'Hello' }] },
    });
    page.event(event('RUN_STARTED'));
    expect(await submitted).toEqual({ commandId: '7' });
    expect(page.reading.end).not.toHaveBeenCalled();
    page.event(event('RUN_FINISHED'));
    expect(page.reading.read).toHaveBeenCalledTimes(2);
    page.end();
    await vi.waitFor(() => expect(page.reading.end).toHaveBeenCalledOnce());
    expect(page.runAgent).toHaveBeenCalledOnce();
  });

  it('stays accepted if its answer is lost', async () => {
    const page = older();
    const submitted = page.submit();
    page.event(event('RUN_STARTED'));
    page.end(new TransportError('The connection was closed'));
    expect(await submitted).toEqual({ commandId: '7' });
    await vi.waitFor(() => expect(page.reading.end).toHaveBeenCalledOnce());
  });

  it('fails with the answer of the server, and the stream goes on', async () => {
    const page = older();
    const submitted = page.submit();
    page.end(new ApiError(409, 'Not now', 'agent_not_ready'));
    await expect(submitted).rejects.toMatchObject({ code: 'agent_not_ready' });
    expect(page.reading.end).toHaveBeenCalledOnce();
  });

  it('is not accepted by an error or by an event of another Agent', async () => {
    const page = older();
    const submitted = page.submit();
    page.event(event('RUN_STARTED', '7', 'agt_2'));
    page.event(event('RUN_ERROR'));
    page.end();
    await expect(submitted).rejects.toThrow('did not say whether it took the message');
  });

  it('needs no events any more after its page is closed', async () => {
    const page = older();
    const submitted = page.submit();
    page.page.abort();
    // Nobody knows yet whether the server has it, so the request itself is not cut off.
    expect(page.sent().signal.aborted).toBe(false);
    page.event(event('RUN_STARTED'));
    expect(await submitted).toEqual({ commandId: '7' });
    expect(page.sent().signal.aborted).toBe(true);
    expect(page.reading.read).not.toHaveBeenCalled();
  });

  it.each(['page', 'over'] as const)(
    'ends the events of an answer that nobody reads (%s)',
    async (end) => {
      const page = older();
      const submitted = page.submit();
      page.event(event('RUN_STARTED'));
      await submitted;
      expect(page.sent().signal.aborted).toBe(false);
      page[end].abort();
      expect(page.sent().signal.aborted).toBe(true);
    },
  );

  it('is looked for with the same body', async () => {
    const page = older();
    const request = { kind: 'answer', answer } as const;
    void page.submit(request).catch(() => undefined);
    page.findOlderInput.mockResolvedValueOnce({
      threadId: 'agt_1',
      runId: '7',
      status: 'running',
    } as never);
    expect(await page.requests.find({ ...message(), request })).toBe('7');
    expect(page.sent().body).toMatchObject({ forwardedProps: { answerContext: answer } });
    const [body, { idempotencyKey }] = page.findOlderInput.mock.calls[0]!;
    expect(body).toEqual(page.sent().body);
    expect(idempotencyKey).toBe('key-1');
  });

  it('tells one that is not there from one that has not started', async () => {
    const page = older();
    const request = { kind: 'message' } as const;
    page.findOlderInput.mockResolvedValueOnce(null);
    expect(await page.requests.find({ ...message(), request })).toBeUndefined();
    page.findOlderInput.mockResolvedValueOnce({
      threadId: 'agt_1',
      runId: null,
      status: 'queued',
    } as never);
    await expect(page.requests.find({ ...message(), request })).rejects.toThrow(
      MessageNotStartedError,
    );
  });

  it('has nothing else to ask for', async () => {
    const { requests, submit } = older();
    expect(Object.keys(requests)).toEqual(['find', 'submit']);
    await expect(
      submit({ kind: 'interrupt', responseId: 'resp_1', turn: 1, revision: 2 }),
    ).rejects.toThrow('cannot send such a message');
  });
});

it('checks the account anew for what it sends, but not for each question', async () => {
  const authorize = vi.fn(async () => {});
  const authorizeInput = vi.fn(async () => {});
  const readCommand = vi.fn(async () => ({}));
  const requests = responsesMessages({
    ...{ authorize, authorizeInput, responses: { readCommand } },
    journal: { agentId: 'agt_1' },
  } as unknown as AgentV2Session);
  await requests.questions!.check();
  await requests.questions!.status('cmd_1');
  expect(authorize).toHaveBeenCalledOnce();
  expect(authorizeInput).not.toHaveBeenCalled();
  expect(readCommand).toHaveBeenCalledWith('cmd_1', { timeoutMs: 5000 });
  expect(requests.change).toBeDefined();
  expect(requests.interruption).toBeDefined();
});
