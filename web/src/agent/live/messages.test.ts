import type { V2CommandStatus } from '@cma/client';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { conversationFromTranscript } from '../conversation';
import { noInput, savedInput, type OwnMessage, type SavedInput } from './input';
import { InputStore } from './InputStore';
import { AgentMessages, type MessageList } from './messages';

beforeEach(() => void vi.useFakeTimers({ now: Date.UTC(2026, 8, 1) }));
afterEach(() => void vi.useRealTimers());
const settle = (ms = 0) => vi.advanceTimersByTimeAsync(ms);

const listed = { commandId: 'cmd-9', responseId: 'resp-9', revision: 4, text: 'Later' };

function open({
  saved = noInput,
  withList = true,
}: { saved?: SavedInput; withList?: boolean } = {}) {
  const store = new InputStore(
    { read: () => savedInput({ ...noInput, ...saved }), write: () => {} },
    () => 'sign-in-1',
    () => false,
  );
  const check = async () => {};
  const submit = vi.fn(async ({ id }: OwnMessage) => ({ commandId: `cmd-${id}` }));
  const status = vi.fn(async () => ({ status: 'queued', turn_sequence: null }) as V2CommandStatus);
  const servers = {
    input: { check, submit },
    questions: { check, status, readable: async () => true },
  };
  const change = vi.fn<MessageList['server']['change']>().mockResolvedValue(5);
  const refresh = vi.fn();
  const lookAgain = vi.fn();
  const conversation = conversationFromTranscript({ agentId: 'agt_1', turns: [], throughSeq: 0 });
  const messages = new AgentMessages(
    store,
    servers,
    servers,
    async () => conversation,
    withList ? { server: { check, change }, refresh, lookAgain, hold: vi.fn() } : undefined,
  );
  messages.permit(true);
  const mocks = { submit, status, change, refresh, lookAgain };
  return { messages, store, ...mocks, input: () => store.state() };
}

describe('a press', () => {
  it('is taken once, with its kind of request', async () => {
    const page = open();
    const request = { kind: 'interrupt', responseId: 'resp-1', turn: 3, revision: 7 } as const;
    expect(page.messages.send('Do this', request)).toBe(true);
    expect(page.messages.send('And this')).toBe(false);
    await settle();
    expect(page.submit).toHaveBeenCalledOnce();
    expect(page.submit.mock.calls[0]![0]).toMatchObject({ text: 'Do this', request });
    expect(page.messages.send('And this')).toBe(true);
  });

  it('is not taken while the page may not send', async () => {
    const page = open();
    page.messages.block('sandbox');
    expect(page.messages.send('Hello')).toBe(false);
    await settle();
    expect(page.submit).not.toHaveBeenCalled();
    expect(page.input().messages).toEqual([]);
  });

  it('on a suggested answer does not use what is in the message box', async () => {
    const refused: OwnMessage = {
      id: 'key-1',
      text: 'Hello',
      request: { kind: 'message' },
      delivery: { phase: 'refused' },
    };
    const page = open({ saved: { ...noInput, messages: [refused], inBox: 'key-1' } });
    const answer = { turn_sequence: 3, answer_sequence: 5 };
    expect(page.messages.send('Yes', { kind: 'answer', answer })).toBe(true);
    await settle();
    expect(page.input().inBox).toBe('key-1');
    expect(page.messages.send('Hello')).toBe(true);
    expect(page.input().messages.map(({ id }) => id)).not.toContain('key-1');
  });
});

describe('a page with the list of what waits', () => {
  it('reads it again after the server has taken something, and asks nothing before', async () => {
    const page = open();
    page.messages.showList([listed]);
    page.messages.send('Hello');
    await settle();
    expect(page.refresh).toHaveBeenCalledTimes(1);
    await page.messages.change('cmd-9', { text: 'Earlier' });
    expect(page.refresh).toHaveBeenCalledTimes(2);
    expect(page.change.mock.calls).toMatchObject([[{ commandId: 'cmd-9', text: 'Earlier' }]]);
    expect(page.status).not.toHaveBeenCalled();
    // The new message is not in the list, so it has to be asked about.
    page.messages.showList([{ ...listed, revision: 5, text: 'Earlier' }]);
    await settle();
    expect(page.status).toHaveBeenCalledOnce();
  });

  it('reads the list too when a person asks about a message', async () => {
    const page = open();
    page.messages.send('Hello');
    await settle();
    page.messages.showList([]);
    await settle();
    const { id, delivery } = page.input().messages[0]!;
    const commandId = delivery.phase === 'accepted' ? delivery.commandId : '';
    page.messages.showReviews([commandId]);
    page.status.mockClear();
    expect(page.lookAgain).not.toHaveBeenCalled();
    await page.messages.act(id, 'status');
    expect(page.lookAgain).toHaveBeenCalledOnce();
    expect(page.status).toHaveBeenCalledOnce();
  });

  it('repeats or puts away an edit without an answer', async () => {
    const page = open();
    page.messages.showList([listed]);
    page.change.mockRejectedValueOnce(new TypeError('offline'));
    await page.messages.change('cmd-9', { text: 'Earlier' });
    await page.messages.repeatChange(page.input().changes[0]!.key);
    expect(page.input().changes).toEqual([]);
    page.change.mockRejectedValueOnce(new TypeError('offline'));
    await page.messages.change('cmd-9');
    page.messages.discardChange(page.input().changes[0]!.key);
    expect(page.input().changes).toEqual([]);
    expect(page.change).toHaveBeenCalledTimes(3);
  });
});

it('asks about an accepted message at once if the page has no list', async () => {
  const page = open({ withList: false });
  page.messages.send('Hello');
  await settle();
  expect(page.status).toHaveBeenCalledOnce();
  expect(page.messages.change('cmd-9')).toBeUndefined();
});
