import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { ApiError, createClient, TransportError, type V2CommandStatus } from '@cma/client';
import { deferred } from '../../data/testing/deferred.test-support';
import { retrySentence } from '../../vocabulary/limits';
import { MESSAGE_REFUSED, messageError } from '../controllerError';
import { IdentityChangedError } from '../transport/identity';
import {
  changeInput,
  composer,
  messageView,
  nextKey,
  noInput,
  onScreen,
  restoredInput,
  savedInput,
  type Input,
  type InputEvent,
  type MessageRequest,
  type OwnMessage,
  type ShownMessage,
} from './input';
import {
  askForEnd,
  checkMessage,
  continueMessage,
  FollowingRequestNotSentError,
  MessageNotStartedError,
  sendMessage,
  statusEvent,
  type InputServer,
} from './inputDelivery';
import { inputService, refusal } from './inputService.fixture';
import { messageServer } from './messageServer';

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
  let open = true;
  const report = (event: InputEvent) => {
    if (open) input = changeInput(input, event, Date.now());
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
    accountChanged: () => {
      open = false;
      input = noInput;
    },
  };
  return {
    owner,
    box: () => box,
    type: (text: string) => void (box = text),
    only: () => input.messages[0] as OwnMessage,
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
    /** What is read first, before `conversation` is the answer. */
    reads?: readonly (readonly ShownMessage[] | Error)[];
    check?: readonly (true | Error)[];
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
  const check = [...(answers.check ?? [])];
  const reads = [...(answers.reads ?? [])];
  const server: InputServer = {
    check: async () => {
      const answer = check.shift();
      if (answer instanceof Error) throw answer;
    },
    find: async ({ id }) => next('look up', find, id),
    refresh: async () => {
      requests.push('read');
      const messages = reads.shift() ?? answers.conversation ?? [];
      if (messages instanceof Error) throw messages;
      owner.report({ type: 'conversation', messages });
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

  it('learns which messages it is not if the server does not know its key', async () => {
    const page = openPage();
    const row = (commandId: string) => {
      return { commandId, responseId: 'resp', revision: 1, text: 'Hello' };
    };
    const { server } = scripted(page, { submit: [lost()], find: [lost(), lost()] });
    await sendMessage(page.owner, server, pressed('key-1', 'Hello'));
    page.owner.report({ type: 'queue', rows: [row('cmd-1')] });
    await expect(checkMessage(page.owner, server, 'key-1')).rejects.toThrow();
    expect(page.only().others).toBeUndefined();
    const find = async () => {
      // The list names one more while the question is under way. The message can still be that one.
      page.owner.report({ type: 'queue', rows: [row('cmd-1'), row('cmd-2')] });
      return undefined;
    };
    await checkMessage(page.owner, { ...server, find }, 'key-1');
    expect(page.only()).toMatchObject({ others: ['cmd-1'], delivery: { phase: 'unconfirmed' } });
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

  it('never sends a message again that the server has and has not started', async () => {
    const page = openPage();
    const notStarted = new MessageNotStartedError();
    const { server, requests } = scripted(page, {
      submit: [lost()],
      find: [notStarted, notStarted, 'turn-1'],
    });
    await sendMessage(page.owner, server, pressed('key-1', 'Hello'));
    expect(page.view().text).toMatch(
      /^CMA has this message, but the Agent has not started it yet\./,
    );
    await continueMessage(page.owner, server, 'key-1');
    expect(page.view().status).toBe('Awaiting confirmation');
    await continueMessage(page.owner, server, 'key-1');
    expect(page.view().status).toBe('Sent');
    expect(requests).toEqual(['send key-1', ...Array<string>(3).fill('look up key-1')]);
  });

  it.each([
    [
      422,
      'invalid_response_input',
      'Not sent',
      /^The Agent can’t take this message\. .* Change it/,
    ],
    [
      409,
      'agent_command_not_admissible',
      'Not sent',
      /^The Agent didn’t take this message\. Check/,
    ],
    [404, 'response_not_found', 'Not sent', /^You can’t reach this Agent right now\. Check your/],
    [409, 'agent_command_admission_conflict', 'Awaiting confirmation', /^The Agent changed while/],
    [422, 'a_code_that_nobody_knows', 'Not sent', /^CMA didn’t take this message\. Check the/],
    [409, 'a_code_that_nobody_knows', 'Awaiting confirmation', /^We can’t confirm this message/],
  ])('never shows the server’s own words: %i %s', async (status, code, said, text) => {
    const page = openPage();
    const { server } = scripted(page, { submit: [problem(status, code)] });
    await sendMessage(page.owner, server, pressed('key-1', 'Hello'));
    expect(page.view().status).toBe(said);
    expect(page.view().text).toMatch(text);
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

  describe('the reason of a refusal', () => {
    const stopped = () => 'It has stopped.';
    const reasonOf = async (error: ApiError, known?: () => string | undefined) => {
      const page = openPage();
      const { server } = scripted(page, { submit: [error] });
      await sendMessage(page.owner, { ...server, stopped: known }, pressed('key-1', 'Hello'));
      return page.view().text;
    };

    it.each([400, 404, 410, 413, 422])('is not missing for an unknown code: %i', async (status) => {
      const error = problem(status, 'a_code_that_nobody_knows');
      expect(await reasonOf(error, stopped)).toBe(MESSAGE_REFUSED);
    });

    it.each(['agent_command_not_admissible', 'agent_not_ready'])(
      'says that the Agent has stopped, as soon as the page knows it: %s',
      async (code) => {
        const error = problem(409, code);
        expect(await reasonOf(error, stopped)).toBe('It has stopped.');
        expect(await reasonOf(error, () => undefined)).toBe(messageError(error));
      },
    );

    it('does not put another refusal down to that', async () => {
      const error = problem(422, 'invalid_response_input');
      expect(await reasonOf(error, stopped)).toBe(messageError(error));
    });
  });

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
    expect(onScreen(page.owner.state())).toEqual({ waiting: [], others: [] });
  });

  it('says at the message itself what happened to it', async () => {
    const page = openPage();
    const { server } = scripted(page, { submit: [lost()], find: [undefined] });
    await sendMessage(page.owner, server, pressed('key-1', 'Hello', interrupt));
    page.type('Another thought');
    expect(page.only().text).toBe('Hello');
    expect(page.view().text).toMatch(/^We can’t confirm this message arrived\./);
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

/** A page that opens with a message whose answer was lost. */
const openUnconfirmed = () => {
  const { id, text, request, from } = pressed('key-1', 'Hello');
  const message = { id, text, request, from, delivery: { phase: 'unconfirmed' } } as const;
  return openPage({ ...noInput, messages: [message] });
};
const offline = () => new TypeError('Failed to fetch');
const asks = [
  ['a person asks', continueMessage],
  [
    'the page asks by itself',
    (...question: Parameters<typeof checkMessage>) => checkMessage(...question).catch(() => false),
  ],
] as const;

it('shows nothing of a question that the page asks by itself and that fails', async () => {
  const page = openUnconfirmed();
  const { server, requests } = scripted(page, { find: [problem(503, 'response_unavailable', 1)] });
  const before = page.owner.state();
  const asking = checkMessage(page.owner, server, 'key-1');
  expect(page.owner.state()).toBe(before);
  await expect(asking).rejects.toMatchObject({ status: 503 });
  expect(requests).toEqual(['look up key-1']);
  expect(page.owner.state()).toBe(before);
});

it('says what the page has found out by itself about a message that has not started', async () => {
  const page = openUnconfirmed();
  const { server } = scripted(page, { find: [new MessageNotStartedError(), 'turn-1'] });
  // The message is not heard yet: only the next question can name its turn.
  expect(await checkMessage(page.owner, server, 'key-1')).toBe(false);
  expect(page.view().status).toBe('Awaiting confirmation');
  expect(page.view().text).toMatch(/^CMA has this message, but the Agent has not started it yet\./);
  expect(await checkMessage(page.owner, server, 'key-1')).toBe(true);
  expect(page.view().status).toBe('Sent');
});

it.each([
  ['finds the message', 'cmd-1', ['read']],
  ['finds nothing', undefined, ['read', 'send key-1']],
] as const)(
  'a press on “Try again” counts while the page asks by itself and %s',
  async (_, found, sent) => {
    const page = openUnconfirmed();
    const { server, requests } = scripted(page, { submit: ['cmd-1'] });
    const [forItself, forPress] = [deferred<string | undefined>(), deferred<undefined>()];
    const answers = ({ promise }: { promise: Promise<string | undefined> }) => ({
      ...server,
      find: () => promise,
    });
    const asking = checkMessage(page.owner, answers(forItself), 'key-1');
    const pressing = continueMessage(page.owner, answers(forPress), 'key-1');
    forItself.resolve(found);
    expect(await asking).toBe(true);
    const checking = 'Checking whether your message arrived…';
    expect(page.view().status).toBe(found ? 'Sent' : checking);
    forPress.resolve(undefined);
    await pressing;
    expect(requests).toEqual(sent);
    expect(page.view().status).toBe('Sent');
  },
);

describe('a question about a message holds its text', () => {
  it.each(asks)('so nobody hears it before the account is checked: %s', async (_, ask) => {
    const page = openUnconfirmed();
    const { server, requests } = scripted(page, { check: [offline()] });
    await ask(page.owner, server, 'key-1');
    expect(requests).toEqual([]);
    expect(page.view().status).toBe('Awaiting confirmation');
    expect(page.canSend()).toBe(true);
  });
});

describe('another account signed in with this browser', () => {
  const changed = () => new IdentityChangedError();
  /** The client reports what stopped a request as the cause of its own error. */
  const wrapped = () => new TransportError('Could not send', { cause: changed() });
  const send = (page: ReturnType<typeof openPage>, server: InputServer) =>
    sendMessage(page.owner, server, pressed('key-1', 'Hello'));

  it.each<[string, Parameters<typeof scripted>[1], readonly string[]]>([
    ['before the message leaves the page', { check: [changed()] }, []],
    ['while the message leaves the page', { submit: [wrapped()] }, ['send key-1']],
    [
      'before the question about it',
      { submit: [lost()], check: [true, changed()] },
      ['send key-1'],
    ],
  ])('%s: nothing of it stays, and nothing goes back into the box', async (_, answers, sent) => {
    const page = openPage();
    const { server, requests } = scripted(page, answers);
    await send(page, server);
    expect(requests).toEqual(sent);
    expect(page.owner.state()).toEqual(noInput);
    expect(page.box()).toBe('');
    expect(send(page, server)).toBeUndefined();
  });

  it.each(asks)('before a message from earlier is asked about: %s', async (_, ask) => {
    const page = openUnconfirmed();
    const { server, requests } = scripted(page, { check: [changed()] });
    await ask(page.owner, server, 'key-1');
    expect(requests).toEqual([]);
    expect(page.owner.state()).toEqual(noInput);
  });
});

describe('before the request leaves the page', () => {
  it.each([{ kind: 'message' }, interrupt] as const)(
    'a failed check of the account means that nothing was sent: $kind',
    async (request) => {
      const page = openPage();
      const { server, requests } = scripted(page, { check: [offline()] });
      await sendMessage(page.owner, server, pressed('key-1', 'Hello', request));
      expect(requests).toEqual([]);
      expect(page.view().status).toBe('Not sent');
      expect(page.box()).toBe('Hello');
      expect(page.canSend()).toBe(true);
    },
  );

  it.each([
    ['the check of the account fails', { check: [true, true, offline()] }],
    [
      'the interruption stops by itself',
      { submit: [lost(), new FollowingRequestNotSentError(lost())] },
    ],
  ] as const)('an earlier attempt can still arrive when %s', async (_, answers) => {
    const page = openPage();
    const { server } = scripted(page, { submit: [lost()], ...answers });
    const asking = { ...server, find: undefined };
    await sendMessage(page.owner, asking, pressed('key-1', 'Hello', interrupt));
    await continueMessage(page.owner, asking, 'key-1');
    expect(page.view().status).toBe('Awaiting confirmation');
    expect(page.box()).toBe('');
  });

  it('says at once whether it took the press', async () => {
    const page = openPage();
    const { server } = scripted(page, { submit: ['cmd-1'] });
    const sending = sendMessage(page.owner, server, pressed('key-1', 'Hello'));
    expect(sending).toBeInstanceOf(Promise);
    expect(page.view().status).toBe('Sending…');
    expect(sendMessage(page.owner, server, pressed('key-2', 'Second'))).toBeUndefined();
    await sending;
    expect(page.owner.state().messages.map(({ id }) => id)).toEqual(['key-1']);
  });

  it('leaves a refused suggestion out of the message box', async () => {
    const page = openPage();
    const { server } = scripted(page, { submit: [problem(422, 'invalid_response_input')] });
    const request = { kind: 'answer', answer: { turn_sequence: 3, answer_sequence: 5 } } as const;
    await sendMessage(page.owner, server, { ...pressed('key-1', 'Yes', request), box: false });
    expect(page.box()).toBe('');
    expect(page.view()).toMatchObject({
      status: 'Not sent',
      actions: [{ label: 'Restore to draft', enabled: true }, { label: 'Dismiss' }],
    });
  });

  it('gives a suggestion back that the person had changed in the message box', async () => {
    const page = openPage();
    const { server } = scripted(page, { submit: [problem(422, 'invalid_response_input')] });
    const answer = { turn_sequence: 3, answer_sequence: 5 };
    const request = { kind: 'answer', answer, written: true } as const;
    await sendMessage(page.owner, server, pressed('key-1', 'Yes, tomorrow', request));
    expect(page.box()).toBe('Yes, tomorrow');
  });

  it.each([
    ['agent_command_not_admissible', 409, true],
    ['agent_not_ready', 409, true],
    ['invalid_answer_context', 422, true],
    ['responses_field_unsupported', 422, true],
    ['invalid_response_input', 422, undefined],
    ['admission_paused', 503, undefined],
  ])('says after %s whether the server takes another answer', async (code, status, closed) => {
    const refusedWith = async (request: MessageRequest) => {
      const page = openPage();
      const { server } = scripted(page, { submit: [problem(status, code)] });
      await sendMessage(page.owner, server, { ...pressed('key-1', 'Yes', request), box: false });
      return page.owner.state().messages[0]!.delivery;
    };
    const answer = { turn_sequence: 3, answer_sequence: 5 };
    const ofAnswer = await refusedWith({ kind: 'answer', answer });
    expect(ofAnswer).toMatchObject({ phase: 'refused' });
    expect((ofAnswer as { closed?: true }).closed).toBe(closed);
    expect(await refusedWith({ kind: 'message' })).not.toHaveProperty('closed', true);
  });
});

const notAdmitted = () => problem(409, 'response_interrupt_not_admitted');
/** The press goes on as an ordinary message, like `InputServer` allows it. */
const goingOn = ({ server }: ReturnType<typeof scripted>): InputServer => ({
  ...server,
  find: undefined,
  submit: async (message, rekeyed) => {
    if (message.request.kind !== 'interrupt') return server.submit(message, rekeyed);
    try {
      return await server.submit(message, rekeyed);
    } catch (error) {
      if (!(error instanceof ApiError) || error.code !== 'response_interrupt_not_admitted')
        throw error;
    }
    const request = { kind: 'message' } as const;
    return server.submit({ ...message, id: await rekeyed(request), request }, rekeyed);
  },
});

describe('an interruption whose response ended first', () => {
  const press = pressed('key-1', 'Hello', interrupt);

  it('is not sent if its next request is refused too', async () => {
    const page = openPage();
    const { requests, server } = scripted(page, {
      submit: [notAdmitted(), problem(429, 'rate_limited', 40)],
    });
    await sendMessage(page.owner, goingOn({ requests, server }), press);
    expect(requests).toEqual(['send key-1', `send ${nextKey('key-1')}`]);
    expect(page.only()).toMatchObject({ id: nextKey('key-1'), delivery: { phase: 'refused' } });
    expect(page.box()).toBe('Hello');
  });

  it('comes to the same next key when the page was closed before it was saved', async () => {
    const page = openPage();
    const saved: Input[] = [];
    const first = scripted(page, { submit: [notAdmitted(), lost()] });
    const owner = {
      ...page.owner,
      report: (event: InputEvent) => {
        // The browser saves nothing any more once the press is saved.
        if (saved.length === 0) saved.push(page.owner.state());
        page.owner.report(event);
      },
    };
    await sendMessage(owner, goingOn(first), press);

    const reopened = openPage(saved[0]);
    expect(reopened.only()).toMatchObject({ id: 'key-1', delivery: { phase: 'unconfirmed' } });
    // The next key may have arrived from the page before, so no refusal is certain here.
    const second = scripted(reopened, { submit: [notAdmitted(), problem(429, 'rate_limited')] });
    await continueMessage(reopened.owner, goingOn(second), 'key-1');
    const next = `send ${nextKey('key-1')}`;
    expect(second.requests).toEqual(['read', 'send key-1', 'read', next]);
    expect(reopened.view().status).toBe('Awaiting confirmation');
    expect(reopened.box()).toBe('');
  });
});

/**
 * The first request arrived, and its answer was lost. The person tries again, and after the
 * conversation was read they sign in with another browser. The server looks for the key within the
 * new sign-in only, so it does not find the first copy.
 */
describe('a request that is repeated right after a new sign-in elsewhere', () => {
  const paused = () => problem(503, 'admission_paused', 40);
  const ran = (text: string): ShownMessage => ({ sequence: 5, text, commandId: 'cmd-1' });
  const repeat = async (
    answers: Parameters<typeof scripted>[1],
    request: MessageRequest = interrupt,
  ) => {
    const page = openPage();
    const script = scripted(page, answers);
    const { requests } = script;
    const asked = request.kind === 'interrupt' ? goingOn(script) : script.server;
    await sendMessage(page.owner, asked, pressed('key-1', 'Hello', request));
    requests.length = 0;
    const again = () => continueMessage(page.owner, asked, page.only().id);
    await again();
    return { page, requests, again };
  };

  it('does not send a text a second time that ran in between', async () => {
    const { page, requests } = await repeat({
      submit: [lost(), notAdmitted()],
      reads: [[], [ran('Hello')]],
    });
    expect(requests).toEqual(['read', 'send key-1', 'read']);
    expect(page.only()).toMatchObject({ id: 'key-1', delivery: { commandId: 'cmd-1' } });
    expect(onScreen(page.owner.state())).toEqual({ waiting: [], others: [] });
  });

  it('leaves it to the person if other messages ran in between', async () => {
    const { page, requests } = await repeat({
      submit: [lost(), notAdmitted()],
      reads: [[], [ran('Edited elsewhere')]],
    });
    expect(requests).toEqual(['read', 'send key-1', 'read']);
    expect(page.only().delivery).toEqual({ phase: 'unknown', because: 'moved-on' });
    expect(page.view().actions[0]).toMatchObject({ type: 'returned', enabled: true });
  });

  it('sends nothing by itself if the conversation cannot be read, and can be asked again', async () => {
    const { page, requests, again } = await repeat({
      submit: [lost(), notAdmitted(), notAdmitted(), 'cmd-2'],
      reads: [[], offline()],
    });
    expect(requests).toEqual(['read', 'send key-1', 'read']);
    expect(page.view()).toMatchObject({
      status: 'Awaiting confirmation',
      actions: [{ label: 'Try again', enabled: true }, { label: 'Dismiss' }],
    });
    expect(page.box()).toBe('');
    requests.length = 0;
    await again();
    expect(requests).toEqual(['read', 'send key-1', 'read', `send ${nextKey('key-1')}`]);
    expect(page.view().status).toBe('Sent');
  });

  // The refusal has named 40 seconds. What the page reads after it does not change them.
  it.each([
    ['cannot be read', offline(), 'unconfirmed', 40_000],
    ['cannot be read for longer', problem(429, 'rate_limited', 90), 'unconfirmed', 90_000],
    ['has gone on', [ran('Edited elsewhere')], 'unknown', 40_000],
    ['shows nothing new', [], 'refused', 40_000],
  ] as const)(
    'holds the time that the server named if the conversation %s',
    async (_, reading, phase, wait) => {
      const { page } = await repeat({ submit: [lost(), paused()], reads: [[], reading] });
      expect(page.only().delivery.phase).toBe(phase);
      expect(page.owner.state().retryAt).toBe(START + wait);
      expect(page.canSend()).toBe(false);
    },
  );

  it('counts that time from the answer, however long the reading after it takes', async () => {
    const page = openPage();
    const { server } = scripted(page, { submit: [lost(), paused()] });
    let readings = 0;
    const refresh = async () => {
      readings += 1;
      if (readings === 2) vi.setSystemTime(START + 5_000);
    };
    const slow = { ...server, find: undefined, refresh };
    await sendMessage(page.owner, slow, pressed('key-1', 'Hello', interrupt));
    await continueMessage(page.owner, slow, 'key-1');
    expect(readings).toBe(2);
    expect(page.only().delivery.phase).toBe('refused');
    expect(page.owner.state().retryAt).toBe(START + 40_000);
  });

  it('ends for another account that answers this reading', async () => {
    const { page, requests } = await repeat({
      submit: [lost(), notAdmitted()],
      reads: [[], new IdentityChangedError()],
    });
    expect(requests).toEqual(['read', 'send key-1', 'read']);
    expect(page.owner.state()).toEqual(noInput);
  });

  it.each([interrupt, { kind: 'message' }] as const)(
    'says "Not sent" only after the conversation does not show it: $kind',
    async (request) => {
      const find = [undefined, undefined, undefined];
      // The first copy waited, and it ended with its sign-in. So it did not run and never will.
      const ended = await repeat({ submit: [lost(), paused()], find }, request);
      expect(ended.page.view().status).toBe('Not sent');
      expect(ended.page.box()).toBe('Hello');
      const answers = { submit: [lost(), paused()], find, reads: [[], [ran('Hello')]] };
      const over = await repeat(answers, request);
      expect(over.page.box()).toBe('');
      expect(over.page.only().delivery).toMatchObject(
        request.kind === 'interrupt'
          ? { phase: 'accepted', commandId: 'cmd-1', started: true }
          : { phase: 'unknown', because: 'moved-on' },
      );
    },
  );
});

const statusOf = (given: object) =>
  ({
    failure: null,
    delivery: null,
    review_required: false,
    ...given,
  }) as unknown as V2CommandStatus;

it.each([
  ['completed', { status: 'completed', delivery: 'execution_observed' }, 'ran'],
  ['failed after its start', { status: 'failed', delivery: 'execution_observed' }, 'ran'],
  ['was taken out of the queue', { status: 'cancelled', turn_sequence: null }, 'cancelled'],
  ['was stopped after its start', { status: 'cancelled', turn_sequence: 12 }, 'ran'],
  ['expired', { status: 'failed', failure: 'queue_timeout' }, 'expired'],
  ['lost its run', { status: 'failed', failure: 'runtime_lost' }, 'uncertain'],
  ['ended in review', { status: 'failed', review_required: true }, 'uncertain'],
  ['never reached the Agent', { status: 'failed', delivery: 'pre_write_failed' }, 'unsent'],
  ['lost its access', { status: 'failed', failure: 'authority_revoked' }, 'access'],
  ['needs a setup', { status: 'failed', failure: 'connections_required' }, 'setup'],
  ['failed in another way', { status: 'failed', failure: 'execution_failed' }, 'failed'],
] as const)('knows the end of a message that %s', (_, given, outcome) => {
  const event = statusEvent('cmd-1', statusOf(given));
  expect(event).toEqual({ type: 'ended', commandId: 'cmd-1', outcome });
});

it.each([
  ['queue_timeout', 'dispatch_fenced'],
  ['queue_timeout', 'write_confirmed'],
  ['queue_timeout', 'execution_observed'],
  ['queue_timeout', 'runtime_lost'],
  ['queue_timeout', 'recovery_required'],
  ['runtime_lost', null],
  ['runtime_lost', 'runtime_lost'],
  ['runtime_lost', 'recovery_required'],
  ['authority_revoked', null],
  ['connections_required', null],
  ['execution_failed', null],
] as const)('never offers the text again after %s with delivery %s', async (failure, delivery) => {
  const page = openPage();
  const { server } = scripted(page, { submit: ['cmd-1'] });
  await sendMessage(page.owner, server, pressed('key-1', 'Hello'));
  const turn_sequence = delivery === null ? null : 1;
  const ended = statusOf({ status: 'failed', failure, delivery, turn_sequence });
  page.owner.report(statusEvent('cmd-1', ended));
  // The Agent may have worked on it. If it did, the conversation says how that went.
  const [message] = page.owner.state().messages;
  expect(message && page.view().actions.map(({ label }) => label)).toEqual(
    delivery === 'execution_observed' ? undefined : ['Dismiss'],
  );
  page.owner.report({ type: 'returned', id: 'key-1' });
  expect(page.owner.state().inBox).toBeUndefined();
});

it.each([
  ['expired', { failure: 'queue_timeout' }],
  ['never reached the Agent', { failure: 'execution_failed', delivery: 'pre_write_failed' }],
  ['was removed elsewhere', { status: 'cancelled', turn_sequence: null }],
])('offers the text again if the message %s', async (_, given) => {
  const page = openPage();
  const { server } = scripted(page, { submit: ['cmd-1'] });
  await sendMessage(page.owner, server, pressed('key-1', 'Hello'));
  page.owner.report(statusEvent('cmd-1', statusOf({ status: 'failed', ...given })));
  expect(page.view().actions.map(({ label }) => label)).toEqual(['Restore to draft', 'Dismiss']);
});

const working = { status: 'in_progress', delivery: 'dispatch_fenced' };
it.each([
  ['waits', { status: 'queued' }, undefined],
  ['runs', { status: 'in_progress', delivery: 'execution_observed' }, undefined],
  ['needs a review', { ...working, review_required: true }, 'review'],
  ['has to be recovered', { ...working, delivery: 'recovery_required' }, 'uncertain'],
  ['has just lost its runtime', { ...working, delivery: 'runtime_lost' }, 'uncertain'],
] as const)('leaves a message open that %s', (_, given, notice) => {
  const event = statusEvent('cmd-1', statusOf(given));
  expect(event).toEqual({ type: 'observed', commandId: 'cmd-1', notice });
});

describe('what became of an accepted message', () => {
  const unread = 'Message status could not be confirmed. Refresh status.';
  const uncertain =
    'We can’t tell what the Agent did with this message. Check the conversation before you send it again.';
  const unknown = () => problem(404, 'response_not_found');
  const review = statusOf({ ...working, review_required: true });

  it.each<
    [
      string,
      {
        status?: readonly (V2CommandStatus | Error)[];
        readable?: readonly (boolean | Error)[];
        check?: readonly (true | Error)[];
      },
      { asked: string; status?: string },
    ]
  >([
    ['the server names its end', { status: [statusOf({ status: 'completed' })] }, { asked: 's' }],
    ['the server needs a review', { status: [review] }, { asked: 's', status: 'Needs review' }],
    ['the network fails', { status: [lost()] }, { asked: 's', status: unread }],
    ['the server is busy', { status: [problem(503, 'x')] }, { asked: 's', status: unread }],
    ['the account cannot be checked', { check: [offline()] }, { asked: '', status: unread }],
    ['the sign-in expired', { status: [problem(401, 'x')] }, { asked: 's', status: 'Sent' }],
    ['access was taken away', { status: [problem(403, 'x')] }, { asked: 's', status: 'Sent' }],
    [
      'the Agent is not there for this person either',
      { status: [unknown()], readable: [false] },
      { asked: 'sr', status: 'Sent' },
    ],
    [
      'nobody can say whether the Agent is there',
      { status: [unknown()], readable: [lost()] },
      { asked: 'sr', status: 'Sent' },
    ],
    [
      'access was away for a moment',
      { status: [unknown(), statusOf({ status: 'queued' })], readable: [true] },
      { asked: 'srs', status: 'Sent' },
    ],
    [
      'the second question has no answer',
      { status: [unknown(), lost()], readable: [true] },
      { asked: 'srs', status: unread },
    ],
    [
      'the server does not know it, twice',
      { status: [unknown(), unknown()], readable: [true] },
      { asked: 'srs', status: uncertain },
    ],
  ])('when %s', async (_, answers, expected) => {
    const page = openPage();
    await sendMessage(
      page.owner,
      scripted(page, { submit: ['cmd-1'] }).server,
      pressed('key-1', 'Hello'),
    );
    let asked = '';
    const next = <T>(name: string, list: readonly (T | Error)[] | undefined, index: number) => {
      asked += name;
      const answer = list?.[index];
      if (answer === undefined) throw new Error(`Unexpected question: ${name}`);
      if (answer instanceof Error) throw answer;
      return answer;
    };
    let statuses = 0;
    await askForEnd(
      page.owner,
      {
        check: async () => {
          const answer = answers.check?.[0];
          if (answer instanceof Error) throw answer;
        },
        status: async () => next('s', answers.status, statuses++),
        readable: async () => next('r', answers.readable, 0),
      },
      'cmd-1',
    );
    expect(asked).toBe(expected.asked);
    expect(page.owner.state().messages).toHaveLength(expected.status === undefined ? 0 : 1);
    if (expected.status === undefined) return;
    expect(page.view().status).toBe(expected.status);
    expect(page.only().text).toBe('Hello');
    const labels = page.view().actions.map(({ label }) => label);
    expect(labels).toEqual(
      expected.status === 'Sent'
        ? []
        : [...(expected.status === uncertain ? [] : ['Refresh status']), 'Dismiss'],
    );
  });

  it.each([
    ['the sign-in expired', problem(401, 'x'), true],
    ['access was taken away', problem(403, 'x'), true],
    ['the Agent is not there for this person either', unknown(), false],
  ])('says to a person who has asked that %s', async (_, error, readable) => {
    const page = openPage();
    await sendMessage(
      page.owner,
      scripted(page, { submit: ['cmd-1'] }).server,
      pressed('key-1', 'Hello'),
    );
    page.owner.report({ type: 'observed', commandId: 'cmd-1', notice: 'review' });
    const questions = {
      check: async () => {},
      status: async () => {
        throw error;
      },
      readable: async () => readable,
    };
    const before = page.owner.state();
    await askForEnd(page.owner, questions, 'cmd-1');
    expect(page.owner.state()).toBe(before);
    await askForEnd(page.owner, questions, 'cmd-1', true);
    expect(page.view()).toMatchObject({
      status: 'Needs review',
      text: expect.stringContaining('Its status could not be read just now.'),
    });
  });

  it('is nobody’s business after another account signed in', async () => {
    const page = openPage();
    await sendMessage(
      page.owner,
      scripted(page, { submit: ['cmd-1'] }).server,
      pressed('key-1', 'Hello'),
    );
    const check = async () => {
      throw new IdentityChangedError();
    };
    const never = async () => {
      throw new Error('Asked for another account');
    };
    await askForEnd(page.owner, { check, status: never, readable: never }, 'cmd-1');
    expect(page.owner.state()).toEqual(noInput);
  });
});

describe('what an answer proves', () => {
  it('repeats a key that the server keeps for the person, whatever happened since', async () => {
    let signIn = 'sign-in-1';
    const page = openPage(undefined, () => signIn);
    const { server, requests } = scripted(page, {
      submit: [lost(), lost()],
      conversation: [{ sequence: 1, text: 'From somebody else' }],
    });
    const older = { ...server, find: undefined, keepsKeyMs: 1000 };
    await sendMessage(page.owner, older, pressed('key-1', 'Hello'));
    signIn = 'sign-in-2';
    vi.setSystemTime(START + 999);
    await continueMessage(page.owner, older, 'key-1');
    expect(requests).toEqual(['send key-1', 'read', 'send key-1']);
    // The time counts from the press, not from the last attempt.
    vi.setSystemTime(START + 1000);
    await continueMessage(page.owner, older, 'key-1');
    expect(requests.slice(3)).toEqual(['read']);
    expect(page.view()).toMatchObject({
      status: 'Not confirmed',
      actions: [{ label: 'Restore to draft' }, { label: 'Dismiss' }],
    });
  });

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

  const paused = 'CMA has paused new work. Work that is already running continues.';
  const full = 'Too many Agents are working at the same time.';
  const minute = retrySentence(START + 60_000);
  it.each([
    [503, 'admission_paused', 60, `${paused} ${minute}`],
    [503, 'session_capacity_unavailable', 60, `${full} ${minute}`],
    [
      401,
      'session_renewal_required',
      0,
      'Your sign-in has expired. Reload the page to sign in again.',
    ],
    [403, 'response_forbidden', 0, 'You do not have access to this Agent.'],
    [
      409,
      'sandbox_checkpoint_in_progress',
      0,
      'Progress is being saved. Your input was not accepted. Try again after saving finishes.',
    ],
  ])('%i %s says why nothing was sent and gives the text back', async (...given) => {
    const [status, code, seconds, text] = given;
    const page = openPage();
    const { server, requests } = scripted(page, {
      submit: [problem(status, code, seconds || undefined), 'cmd-1'],
    });
    await sendMessage(page.owner, server, pressed('key-1', 'Hello'));
    for (const { view } of [page, openPage(page.owner.state())])
      expect(view()).toEqual({
        showsText: false,
        status: 'Not sent',
        failed: true,
        text,
        actions: [],
      });
    expect(page.box()).toBe('Hello');
    expect(page.canSend()).toBe(seconds === 0);
    vi.setSystemTime(START + seconds * 1000);
    expect(page.canSend()).toBe(true);
    await sendMessage(page.owner, server, pressed('key-2', 'Hello'));
    expect(requests).toEqual(['send key-1', 'send key-2']);
    expect(page.owner.state().messages.map(({ id }) => id)).toEqual(['key-2']);
  });

  it.each([
    ['admission_paused', paused],
    ['session_capacity_unavailable', full],
    ['sandbox_capacity_unavailable', 'Sandbox capacity is temporarily full.'],
  ])('%s is no failure: the message was not sent and can be sent later', async (code, text) => {
    const page = openPage();
    const { server, requests } = scripted(page, {
      submit: [lost(), problem(503, code, 60)],
      find: [undefined, undefined],
    });
    await sendMessage(page.owner, server, pressed('key-1', 'Hello'));
    await continueMessage(page.owner, server, 'key-1');
    const asked = ['send key-1', 'look up key-1', 'look up key-1', 'read'];
    expect(requests).toEqual([...asked, 'send key-1', 'read']);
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

const agent = 'agt_1';
/** A page that talks to the fake server through the real client. */
function connectedPage(signIn: () => string, network = (send: typeof fetch): typeof fetch => send) {
  const service = inputService();
  const sdk = createClient({ fetch: network(service.fetch) });
  const page = openPage(undefined, signIn);
  const check = async () => undefined;
  const server = {
    ...messageServer(sdk.responsesV2, agent, check),
    check,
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
  };
  return { service, page, server };
}

/** The first message request stays on its way until the test lets it arrive, if ever. */
function firstRequestDelayed() {
  let arrive: (() => Promise<unknown>) | undefined;
  const tab = connectedPage(
    () => 'sign-in-1',
    (send) => (input, init) => {
      if (arrive || !String(input).endsWith('/responses')) return send(input, init);
      arrive = () => send(input, init);
      return Promise.reject(new TypeError('connection closed'));
    },
  );
  return { ...tab, arrive: () => arrive!() };
}

describe('a message that never reached the server', () => {
  type Tab = ReturnType<typeof firstRequestDelayed>;
  const second = async ({ page, server }: Tab) => continueMessage(page.owner, server, 'key-1');
  it.each<[string, (tab: Tab) => Promise<unknown>]>([
    ['never arrives', second],
    [
      'arrives after the lookup, before the second one',
      ({ server, arrive, ...tab }) => {
        const refresh = async () => {
          await arrive();
          await server.refresh();
        };
        return second({ ...tab, arrive, server: { ...server, refresh } });
      },
    ],
    [
      'arrives together with the second one',
      ({ server, arrive, ...tab }) => {
        const submit: InputServer['submit'] = async (...given) => {
          const [answer] = await Promise.all([server.submit(...given), arrive()]);
          return answer;
        };
        return second({ ...tab, arrive, server: { ...server, submit } });
      },
    ],
    [
      'arrives after the second one',
      async (tab) => {
        await second(tab);
        await tab.arrive();
      },
    ],
    [
      'arrives after the message has run',
      async (tab) => {
        await second(tab);
        tab.service.start(tab.service.admitted[0]!);
        tab.service.finish(tab.service.admitted[0]!);
        await tab.arrive();
      },
    ],
  ])('reaches the Agent once when the first request %s', async (_, press) => {
    const tab = firstRequestDelayed();
    await sendMessage(tab.page.owner, tab.server, pressed('key-1', 'Hello'));
    expect(tab.service.received()).toEqual([]);
    expect(tab.page.view().status).toBe('Awaiting confirmation');
    expect(tab.page.canSend()).toBe(true);
    await press(tab);
    expect(tab.service.received()).toHaveLength(1);
    expect(tab.page.view().status).toBe('Sent');
    const sent = tab.service.requests.filter(({ request }) => request.endsWith('/responses'));
    for (const { key, body } of sent)
      expect([key, body]).toEqual([sent[0]!.key, { input: 'Hello', stream: true }]);
  });
});

describe('a message that waits after its answer was lost', () => {
  /** What the page sees of the queue. */
  const list = ({ service, page }: ReturnType<typeof connectedPage>) =>
    page.owner.report({
      type: 'queue',
      rows: service.admitted.flatMap(({ number, state, text, revision }) =>
        state === 'queued'
          ? [
              {
                commandId: `cmd_${String(number)}`,
                responseId: `resp_${String(number)}`,
                revision,
                text,
              },
            ]
          : [],
      ),
    });

  it('goes out again under its key when a person asks, and is there once', async () => {
    const tab = connectedPage(() => 'sign-in-1');
    const running = tab.service.admitElsewhere('First');
    tab.service.start(running);
    const request = { ...interrupt, responseId: 'resp_1', turn: running.turn! };
    tab.service.state.interruptions.push({ admitted: true, heard: 'connection lost' });
    const press = {
      ...pressed('key-1', 'Do this first', request),
      from: { signIn: 'sign-in-1', after: 100 },
    };
    await sendMessage(tab.page.owner, tab.server, press);
    list(tab);
    expect(tab.page.owner.state().messages).toHaveLength(2);
    await continueMessage(tab.page.owner, tab.server, 'key-1');
    // Its repeated request was answered with its receipt. Nobody could look for it before.
    expect(tab.service.requests.some(({ request }) => /receipt$/.test(request))).toBe(false);
    expect(tab.service.received()).toEqual(['First (running)', 'Do this first (queued)']);
    expect(tab.page.owner.state().messages).toHaveLength(1);
    expect(tab.page.view().status).toBe('Queued');
  });

  it('is not held back by an equal text of another tab', async () => {
    const tab = connectedPage(() => 'sign-in-1');
    tab.service.answers.push({ admitted: false, heard: 'connection lost' });
    await sendMessage(tab.page.owner, tab.server, pressed('key-1', 'continue'));
    tab.service.admitElsewhere('continue');
    list(tab);
    await continueMessage(tab.page.owner, tab.server, 'key-1');
    expect(tab.service.received()).toEqual(['continue (queued)', 'continue (queued)']);
    list(tab);
    expect(onScreen(tab.page.owner.state()).waiting).toHaveLength(2);
  });
});

it('waits for the first request of a Stop only, and then one press sends the text once', async () => {
  const page = openPage();
  const { server, requests } = scripted(page, { submit: ['cmd-2'] });
  page.type('Do this first');
  page.owner.report({ type: 'availability', blocked: 'stopping' });
  await sendMessage(page.owner, server, pressed('key-1', page.box(), interrupt));
  expect([requests, page.owner.state().messages, page.box()]).toEqual([[], [], 'Do this first']);
  // Its answer is lost. The page looks for it by itself, and meanwhile the text can go out.
  page.owner.report({ type: 'availability' });
  await sendMessage(page.owner, server, pressed('key-2', page.box(), interrupt));
  expect(requests).toEqual(['send key-2']);
  expect(page.view().status).toBe('Sent');
});

it('sends a refused text once, also after a reload, and its note goes with it', async () => {
  const tab = connectedPage(() => 'sign-in-1');
  tab.service.answers.push({ admitted: false, heard: refusal(503, 'admission_paused') });
  await sendMessage(tab.page.owner, tab.server, pressed('key-1', 'Hello'));
  expect(tab.page.box()).toBe('Hello');

  // The message box has a saved draft of its own, so the text is there after the reload too.
  const page = openPage(tab.page.owner.state());
  page.type('Hello');
  expect(page.view()).toMatchObject({ status: 'Not sent', actions: [] });
  await sendMessage(page.owner, tab.server, pressed('key-2', page.box()));
  expect(tab.service.received()).toEqual(['Hello (queued)']);
  expect(page.owner.state().messages.map(({ id }) => id)).toEqual(['key-2']);
  expect(page.view().status).toBe('Sent');
});

describe('a new sign-in between two attempts', () => {
  /** The message runs, but its answer and every check until the new sign-in are lost. */
  const runWithoutAnswer = async ({ service, page, server }: ReturnType<typeof connectedPage>) => {
    service.answers.push({ admitted: true, heard: 'connection lost' });
    service.state.lookups.push(() => Promise.reject(new TypeError('connection closed')));
    await sendMessage(page.owner, server, pressed('key-1', 'Hello'));
    expect(page.view().status).toBe('Awaiting confirmation');
    service.start(service.admitted[0]!);
    service.signInAgain();
  };

  it('the server itself would run the same key a second time', async () => {
    const tab = connectedPage(() => 'sign-in-1');
    await runWithoutAnswer(tab);
    const message = tab.page.only();
    const request = { kind: 'message' } as const;
    expect(await tab.server.find({ ...message, request })).toBeUndefined();
    await tab.server.submit(message, async () => nextKey(message.id));
    expect(tab.service.received()).toEqual(['Hello (running)', 'Hello (queued)']);
  });

  it('never sends again if this browser saw the new sign-in', async () => {
    let signIn = 'sign-in-1';
    const tab = connectedPage(() => signIn);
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
    const tab = connectedPage(() => 'sign-in-1');
    await runWithoutAnswer(tab);
    await continueMessage(tab.page.owner, tab.server, 'key-1');
    expect(tab.service.received()).toEqual(['Hello (running)']);
    expect(tab.page.view().status).toBe('Not confirmed');
    expect(tab.page.view().text).toContain('The conversation has other messages since then.');
  });

  it('sends again if the new sign-in ended the first copy before it started', async () => {
    const tab = connectedPage(() => 'sign-in-1');
    tab.service.answers.push({ admitted: true, heard: 'connection lost' });
    tab.service.state.lookups.push(() => Promise.reject(new TypeError('connection closed')));
    await sendMessage(tab.page.owner, tab.server, pressed('key-1', 'Hello'));
    tab.service.signInAgain();
    await continueMessage(tab.page.owner, tab.server, 'key-1');
    expect(tab.service.received()).toEqual(['Hello (revoked)', 'Hello (queued)']);
  });
});
