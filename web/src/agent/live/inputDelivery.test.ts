import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { ApiError, createClient, TransportError } from '@cma/client';
import {
  changeInput,
  composer,
  messageView,
  noInput,
  restoredInput,
  savedInput,
  type Input,
  type InputEvent,
  type MessageRequest,
  type ShownMessage,
} from './input';
import { checkMessage, continueMessage, sendMessage, type InputServer } from './inputDelivery';
import { inputService } from './inputService.fixture';

const START = Date.parse('2026-09-16T00:00:00Z');
beforeEach(() => void vi.useFakeTimers({ toFake: ['Date'], now: START }));
afterEach(() => void vi.useRealTimers());

const problem = (status: number, code: string, seconds?: number) =>
  new ApiError(
    status,
    'Refused by the test',
    code,
    undefined,
    seconds === undefined ? undefined : seconds * 1000,
  );
const lost = () => new TransportError('The connection was closed');

/** One page of one tab. Whatever it is told is kept, so that a new page can start from it. */
function openPage(saved?: Input, signIn = () => 'sign-in-1') {
  let input = saved ? restoredInput(JSON.parse(JSON.stringify(savedInput(saved)))) : noInput;
  let box = '';
  const report = (event: InputEvent) => {
    input = changeInput(input, event, Date.now());
  };
  const owner = {
    state: () => input,
    request: (press: InputEvent) => {
      const before = input;
      report(press);
      return input !== before;
    },
    report,
    signIn,
    restore: (text: string) => {
      if (box) return false;
      box = text;
      return true;
    },
  };
  return {
    owner,
    box: () => box,
    type: (text: string) => void (box = text),
    only: () => input.messages[0]!,
    view: () => messageView(input, input.messages[0]!, Date.now()),
    canSend: () => composer(input, Date.now()).canSend,
  };
}
const pressed = (id: string, text: string, request: MessageRequest = { kind: 'message' }) => ({
  id,
  text,
  request,
  from: { signIn: 'sign-in-1', after: 0 },
  box: true,
});
const interrupt: MessageRequest = {
  kind: 'interrupt',
  responseId: 'resp-1',
  turn: 1,
  revision: 2,
};

/** Answers in the order they are listed. A request without an answer fails the test. */
function scripted(
  { owner }: ReturnType<typeof openPage>,
  answers: {
    submit?: readonly (string | Error)[];
    find?: readonly (string | undefined | Error)[];
    conversation?: readonly ShownMessage[];
  },
) {
  const requests: string[] = [];
  const next = <T>(name: string, list: (T | Error)[], key?: string) => {
    requests.push(key ? `${name} ${key}` : name);
    if (!list.length) throw new Error(`Unexpected request: ${name}`);
    const answer = list.shift()!;
    if (answer instanceof Error) throw answer;
    return answer;
  };
  const submit = [...(answers.submit ?? [])];
  const find = [...(answers.find ?? [])];
  const server: InputServer = {
    find: async ({ id }) => next('look up', find, id),
    refresh: async () => {
      requests.push('read');
      owner.report({ type: 'conversation', messages: answers.conversation ?? [] });
    },
    submit: async ({ id }) => ({ commandId: next('send', submit, id) }),
  };
  return { server, requests };
}

describe('what went wrong before', () => {
  it('sends a message that never arrived again under its own key, but only for a person', async () => {
    const page = openPage();
    const { server, requests } = scripted(page, {
      submit: [lost(), 'cmd-1'],
      find: [undefined, undefined, undefined],
    });
    await sendMessage(page.owner, server, pressed('key-1', 'Hello'));
    expect(page.view()).toMatchObject({ status: 'Awaiting confirmation' });
    expect(page.canSend()).toBe(true);
    await checkMessage(page.owner, server, 'key-1');
    expect(requests).toEqual(['send key-1', 'look up key-1', 'look up key-1']);
    await continueMessage(page.owner, server, 'key-1');
    expect(requests.slice(3)).toEqual(['look up key-1', 'read', 'send key-1']);
    expect(page.view().status).toBe('Sent');
  });

  it('looks up a lost answer instead of sending the text as a new message after a reload', async () => {
    const page = openPage();
    const first = scripted(page, { submit: [lost()], find: [lost()] });
    await sendMessage(page.owner, first.server, pressed('key-1', 'Hello'));
    const reopened = openPage(page.owner.state());
    expect(reopened.only()).toMatchObject({ id: 'key-1', text: 'Hello' });
    const second = scripted(reopened, { find: ['cmd-1'] });
    await checkMessage(reopened.owner, second.server, 'key-1');
    expect(reopened.view().status).toBe('Sent');
  });

  it('keeps a refused text while other text is in the box, also after a reload', async () => {
    const page = openPage();
    const { server } = scripted(page, { submit: [problem(422, 'invalid_response_input')] });
    page.type('Another thought');
    await sendMessage(page.owner, server, pressed('key-1', 'Hello'));
    expect(page.box()).toBe('Another thought');
    const reopened = openPage(page.owner.state());
    for (const { only, view } of [page, reopened]) {
      expect(only().text).toBe('Hello');
      expect(view()).toMatchObject({
        status: 'Not sent',
        actions: [{ label: 'Restore to draft', enabled: true }, { label: 'Dismiss' }],
      });
    }
  });

  it.each(['invalid_interrupt_request', 'a_code_that_nobody_knows'])(
    'ends a refused interruption and frees the composer: %s',
    async (code) => {
      const page = openPage();
      const { server, requests } = scripted(page, { submit: [problem(422, code)] });
      await sendMessage(page.owner, server, pressed('key-1', 'Stop, do this', interrupt));
      expect(page.view().status).toBe('Not sent');
      expect(page.box()).toBe('Stop, do this');
      expect(page.canSend()).toBe(true);
      expect(requests).toEqual(['send key-1']);
    },
  );

  it('keeps the command that stops the response, because Stop follows it', async () => {
    const page = openPage();
    const submit = async () => ({ commandId: 'cmd-1', controlId: 'cmd-2' });
    const { server } = scripted(page, {});
    await sendMessage(page.owner, { ...server, submit }, pressed('key-1', 'Now', interrupt));
    const accepted = { phase: 'accepted', commandId: 'cmd-1', controlId: 'cmd-2' };
    expect(openPage(page.owner.state()).only().delivery).toEqual(accepted);
  });

  it('settles an interruption without an answer when the conversation shows it', async () => {
    const page = openPage();
    const { server } = scripted(page, { submit: [lost()] });
    await sendMessage(
      page.owner,
      { ...server, find: undefined },
      pressed('key-1', 'Stop, do this', interrupt),
    );
    page.owner.report({
      type: 'conversation',
      messages: [{ sequence: 5, text: 'Stop, do this', commandId: 'cmd-1' }],
    });
    expect(page.owner.state().messages).toEqual([]);
  });

  it('says at the message itself what happened to it', async () => {
    const page = openPage();
    const { server } = scripted(page, { submit: [lost()], find: [undefined] });
    await sendMessage(page.owner, server, pressed('key-1', 'Hello', interrupt));
    page.type('Another thought');
    expect(page.only().text).toBe('Hello');
    expect(page.view().text).toBe('We can’t confirm this message arrived.');
  });

  it.each([{ kind: 'message' }, interrupt] as const)(
    'names the time of the server and waits exactly as long: $kind',
    async (request) => {
      const page = openPage();
      const { server } = scripted(page, { submit: [problem(429, 'rate_limited', 40), 'cmd-1'] });
      await sendMessage(page.owner, server, pressed('key-1', 'Hello', request));
      expect(page.box()).toBe('Hello');
      expect(page.view().text).toContain('00:00:40');
      expect(composer(page.owner.state(), Date.now()).text).toContain('00:00:40');
      vi.setSystemTime(START + 39_999);
      expect(page.canSend()).toBe(false);
      vi.setSystemTime(START + 40_000);
      expect(page.canSend()).toBe(true);
    },
  );
});

describe('what an answer proves', () => {
  it.each([
    [401, 'session_renewal_required'],
    [403, 'response_forbidden'],
    [429, 'rate_limited'],
  ])(
    '%i is a refusal of the first attempt and leaves an earlier one open',
    async (status, code) => {
      const page = openPage();
      const first = scripted(page, { submit: [problem(status, code)] });
      await sendMessage(page.owner, first.server, pressed('key-1', 'Hello'));
      expect(page.view().status).toBe('Not sent');

      const other = openPage();
      const { server } = scripted(other, {
        submit: [lost(), problem(status, code)],
        find: [undefined, undefined, undefined],
      });
      await sendMessage(other.owner, server, pressed('key-1', 'Hello'));
      await continueMessage(other.owner, server, 'key-1');
      expect(other.view().status).toBe('Awaiting confirmation');
      expect(other.box()).toBe('');
    },
  );

  it.each([
    ['admission_paused', 'CMA has paused new work. Work that is already running continues.'],
    ['session_capacity_unavailable', 'Too many Agents are working at the same time.'],
    ['sandbox_capacity_unavailable', 'Sandbox capacity is temporarily full.'],
  ])('%s is no failure: the message was not sent and can be sent later', async (code, text) => {
    const page = openPage();
    const { server, requests } = scripted(page, {
      submit: [lost(), problem(503, code, 60)],
      find: [undefined, undefined],
    });
    await sendMessage(page.owner, server, pressed('key-1', 'Hello'));
    await continueMessage(page.owner, server, 'key-1');
    expect(requests).toHaveLength(5);
    expect(page.view().status).toBe('Not sent');
    expect(page.view().text).toContain(text);
    expect(page.view().text).toContain('00:01:00');
    expect(page.box()).toBe('Hello');
    expect(page.canSend()).toBe(false);
    vi.setSystemTime(START + 60_000);
    expect(page.canSend()).toBe(true);
  });

  it.each([
    [409, 'agent_command_key_conflict'],
    [422, 'idempotency_key_reused'],
    [409, 'idempotency_recovery_required'],
  ])('%i %s ends without another request and keeps the text', async (status, code) => {
    const page = openPage();
    const { server, requests } = scripted(page, { submit: [problem(status, code)] });
    await sendMessage(page.owner, server, pressed('key-1', 'Hello'));
    expect(requests).toEqual(['send key-1', 'read']);
    expect(page.canSend()).toBe(true);
    expect(page.view()).toMatchObject({
      status: 'Not confirmed',
      actions: [{ label: 'Restore to draft', enabled: true }, { label: 'Dismiss' }],
    });
    expect(page.view().text).toContain('The server may already have received it.');
    await continueMessage(page.owner, server, 'key-1');
    expect(requests).toEqual(['send key-1', 'read']);
  });

  it('keeps the same key while the server still works on it', async () => {
    const page = openPage();
    const { server, requests } = scripted(page, {
      submit: [problem(409, 'idempotency_in_flight')],
      find: [problem(409, 'idempotency_in_flight'), 'cmd-1'],
    });
    await sendMessage(page.owner, server, pressed('key-1', 'Hello'));
    await continueMessage(page.owner, server, 'key-1');
    expect(requests).toEqual(['send key-1', 'look up key-1', 'look up key-1']);
    expect(page.view().status).toBe('Sent');
  });
});

describe('a new sign-in between two attempts', () => {
  const agent = 'agt_1';
  const setup = (signIn: () => string) => {
    const service = inputService();
    const sdk = createClient({ fetch: service.fetch });
    const page = openPage(undefined, signIn);
    const server: InputServer = {
      find: async ({ id, text }) =>
        (
          await sdk.responsesV2.findAgentInputReceipt(
            agent,
            { input: text, stream: true },
            { idempotencyKey: id },
          )
        )?.receipt?.command_id,
      refresh: async () => {
        const messages = service.history(agent).items.flatMap((row): ShownMessage[] => {
          const { type, role, content } = row.kind as Record<string, string>;
          const { message_command_id: commandId } = row as { message_command_id?: string };
          return type === 'message' && role === 'user'
            ? [{ sequence: row.sequence, text: content!, commandId }]
            : [];
        });
        page.owner.report({ type: 'conversation', messages });
      },
      submit: async ({ id, text }) => {
        const { commandId } = await sdk.responsesV2.submitAgentInput(
          agent,
          { input: text, stream: true },
          { idempotencyKey: id },
        );
        return { commandId };
      },
    };
    return { service, page, server };
  };
  /** The message runs, but its answer and every check until the new sign-in are lost. */
  const runWithoutAnswer = async ({ service, page, server }: ReturnType<typeof setup>) => {
    service.answers.push({ admitted: true, heard: 'connection lost' });
    service.state.lookups.push(() => Promise.reject(new TypeError('connection closed')));
    await sendMessage(page.owner, server, pressed('key-1', 'Hello'));
    expect(page.view().status).toBe('Awaiting confirmation');
    service.start(service.admitted[0]!);
    service.signInAgain();
  };

  it('the server itself would run the same key a second time', async () => {
    const tab = setup(() => 'sign-in-1');
    await runWithoutAnswer(tab);
    const message = tab.page.only();
    expect(await tab.server.find!(message)).toBeUndefined();
    await tab.server.submit(message, () => undefined);
    expect(tab.service.received()).toEqual(['Hello (running)', 'Hello (queued)']);
  });

  it('never sends again if this browser saw the new sign-in', async () => {
    let signIn = 'sign-in-1';
    const tab = setup(() => signIn);
    // The conversation cannot help here, so only the sign-in can stop the second copy.
    const server = { ...tab.server, refresh: async () => undefined };
    await runWithoutAnswer(tab);
    signIn = 'sign-in-2';
    await continueMessage(tab.page.owner, server, 'key-1');
    expect(tab.service.received()).toEqual(['Hello (running)']);
    expect(tab.page.only().text).toBe('Hello');
    expect(tab.page.canSend()).toBe(true);
    expect(tab.page.view()).toMatchObject({
      status: 'Not confirmed',
      actions: [{ label: 'Restore to draft', enabled: true }, { label: 'Dismiss' }],
    });
    expect(tab.page.view().text).toMatch(/^We can’t find out whether this message arrived\./);
  });

  it('never sends again if the sign-in happened elsewhere and the conversation shows the message', async () => {
    const tab = setup(() => 'sign-in-1');
    await runWithoutAnswer(tab);
    await continueMessage(tab.page.owner, tab.server, 'key-1');
    expect(tab.service.received()).toEqual(['Hello (running)']);
    expect(tab.page.view().status).toBe('Not confirmed');
    expect(tab.page.view().text).toContain('The conversation has other messages since then.');
  });

  it('sends again if the new sign-in ended the first copy before it started', async () => {
    const tab = setup(() => 'sign-in-1');
    tab.service.answers.push({ admitted: true, heard: 'connection lost' });
    tab.service.state.lookups.push(() => Promise.reject(new TypeError('connection closed')));
    await sendMessage(tab.page.owner, tab.server, pressed('key-1', 'Hello'));
    tab.service.signInAgain();
    await continueMessage(tab.page.owner, tab.server, 'key-1');
    expect(tab.service.received()).toEqual(['Hello (revoked)', 'Hello (queued)']);
  });
});
