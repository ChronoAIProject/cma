import { afterEach, beforeEach, expect, it, vi } from 'vitest';
import { ApiError, TransportError } from '@cma/client';
import {
  changeInput,
  composer,
  messageView,
  noInput,
  perhapsShown,
  restoredInput,
  savedInput,
  type Input,
  type InputEvent,
  type InputMessage,
  type MessageRequest,
  type ShownMessage,
} from './input';
import { checkMessage, continueMessage, sendMessage, type InputServer } from './inputDelivery';

/** A small seeded generator keeps a failing sequence repeatable. */
function random(seed: number) {
  let state = seed;
  return (count: number) => {
    state = (state * 1_103_515_245 + 12_345) % 2_147_483_648;
    return Math.floor((state / 2_147_483_648) * count);
  };
}

const START = Date.parse('2026-09-16T00:00:00Z');
beforeEach(() => void vi.useFakeTimers({ toFake: ['Date'], now: START }));
afterEach(() => void vi.useRealTimers());

interface Command {
  readonly id: string;
  readonly key: string;
  readonly signIn: number;
  /** An interrupting message runs before all others that wait. */
  readonly interrupts: boolean;
  text: string;
  revision: number;
  state: 'waiting' | 'ran' | 'removed' | 'expired' | 'revoked';
}
/** A request of a page that has no answer yet. It is answered by a later step or never. */
interface Pending {
  readonly page: number;
  readonly answer: () => void;
}

/**
 * A tab, the server behind it, and other tabs and browsers of the same person. Requests can
 * be answered late, never, or arrive after the page gave up. The server keeps its keys per
 * sign-in, as the real one does.
 */
function world(seed: number) {
  const pick = random(seed);
  const signIn = { server: 1, browser: 1 };
  const commands: Command[] = [];
  const conversation: ShownMessage[] = [];
  const submissions: { readonly key: string; readonly text: string; readonly page: number }[] = [];
  const late: { readonly key: string; readonly arrive: () => void }[] = [];
  const asked = new Set<string>();
  const takenBack = new Set<string>();
  /** The new key of a press whose first key was refused, by that first key. */
  const rekeyed = new Map<string, string>();
  let pending: Pending[] = [];
  let page = 0;
  let presses = 0;
  let box = '';
  let input: Input = noInput;
  const violations: string[] = [];

  const known = (key: string) =>
    commands.find((command) => command.key === key && command.signIn === signIn.server);
  /** `after` is the response that the message interrupts. It has to be the running one still. */
  const admit = (key: string, text: string, sentUnder = signIn.server, after?: number) => {
    // A request of an old sign-in is not admitted any more.
    if (sentUnder !== signIn.server) return undefined;
    const existing = known(key);
    if (existing) return existing;
    const interrupts = after !== undefined;
    if (interrupts && after !== conversation.length)
      throw new ApiError(409, 'Ended', 'response_interrupt_not_admitted');
    const id = `cmd-${commands.length + 1}`;
    const base = { id, key, signIn: sentUnder, interrupts, text };
    const command: Command = { ...base, revision: 1, state: 'waiting' };
    commands.push(command);
    return command;
  };
  const waits = (matches: (command: Command) => boolean) =>
    commands.find((command) => command.state === 'waiting' && matches(command));

  const report = (event: InputEvent, from = page) => {
    if (from !== page) return;
    const before = input;
    input = changeInput(input, event, Date.now());
    for (const id of perhapsShown(before, input)) {
      const { request } = input.messages.find((message) => message.id === id)!;
      void checkMessage(tab.owner, serverFor(request), id);
    }
    const about = 'id' in event ? [event.id, ...('to' in event ? [event.to] : [])] : undefined;
    if (about === undefined || event.type === 'pressed') return;
    for (const message of before.messages)
      if (!about.includes(message.id) && !input.messages.includes(message))
        violations.push(`${event.type} of ${about.join()} changed ${message.id}`);
  };
  const refresh = (from = page) => {
    report({ type: 'conversation', messages: [...conversation] }, from);
    const rows = commands.filter(({ state }) => state === 'waiting');
    report(
      {
        type: 'queue',
        rows: rows.map(({ id, revision, text }) => ({
          commandId: id,
          responseId: `resp-${id}`,
          revision,
          text,
        })),
      },
      from,
    );
    for (const { id, text, state } of commands)
      if (state === 'expired' || state === 'revoked')
        report(
          {
            type: 'ended',
            commandId: id,
            text,
            outcome: state === 'expired' ? 'expired' : 'access',
          },
          from,
        );
  };
  const wait = <T>(answer: () => T) => {
    const from = page;
    return new Promise<T>((resolve, reject) => {
      pending.push({
        page: from,
        answer: () => {
          try {
            resolve(answer());
          } catch (error) {
            reject(error as Error);
          }
        },
      });
    });
  };
  const failure = (key: string) => {
    const refusals = [
      new TransportError('The connection was closed'),
      new ApiError(503, 'Unavailable', 'response_unavailable'),
      new ApiError(403, 'Forbidden', 'response_forbidden'),
      new ApiError(429, 'Busy', 'rate_limited', undefined, 5000),
      new ApiError(429, 'Busy', 'rate_limited'),
      // Only a key that has no message, and cannot get one any more, is refused for certain.
      ...(known(key) || late.some((request) => request.key === key)
        ? []
        : [
            new ApiError(422, 'Invalid', 'invalid_response_input'),
            new ApiError(503, 'Paused', 'admission_paused', undefined, 3000),
          ]),
    ];
    return refusals[pick(refusals.length)]!;
  };

  const openPage = () => {
    const own = page;
    const owner = {
      state: () => input,
      request: (press: InputEvent) => {
        const before = input;
        report(press, own);
        return input !== before;
      },
      report: (event: InputEvent) => report(event, own),
      signIn: () => `sign-in-${signIn.browser}`,
      restore: (text: string) => {
        if (own !== page || box) return false;
        box = text;
        return true;
      },
    };
    const server: InputServer = {
      find: ({ id }) =>
        wait(() => {
          if (!pick(4)) throw failure(id);
          return known(id)?.id;
        }),
      refresh: () =>
        wait(() => {
          if (!pick(5)) throw new TransportError('The connection was closed');
          refresh(own);
        }),
      submit: async ({ id, text, request }, rekey) => {
        if (request?.kind !== 'interrupt') return submit(id, text);
        try {
          return await submit(id, text, request.turn);
        } catch (error) {
          const code = error instanceof ApiError ? error.code : undefined;
          if (code !== 'response_interrupt_not_admitted') throw error;
        }
        // The response ended first, so the same press goes on as an ordinary message.
        const to = `${id}-ordinary`;
        rekeyed.set(id, to);
        rekey(to, { kind: 'message' });
        return submit(to, text);
      },
    };
    const submit = (id: string, text: string, after?: number) => {
      submissions.push({ key: id, text, page: own });
      const sentUnder = signIn.server;
      return wait(() => {
        const what = pick(5);
        if (what === 0) {
          // The page gives up, but the request is still on its way.
          late.push({ key: id, arrive: () => admit(id, text, sentUnder, after) });
          throw new TransportError('The connection was closed');
        }
        if (what === 1) throw failure(id);
        const command = admit(id, text, sentUnder, after);
        if (what === 2 || !command) throw new TransportError('The connection was closed');
        return { commandId: command.id };
      });
    };
    return { owner, server };
  };
  let tab = openPage();
  const reopen = () => {
    const saved = JSON.stringify(savedInput(input));
    page += 1;
    pending = [];
    input = restoredInput(JSON.parse(saved));
    tab = openPage();
    refresh();
    for (const { id, request, delivery } of input.messages)
      if (delivery.phase === 'unconfirmed') void checkMessage(tab.owner, serverFor(request), id);
  };
  /** The server has no question for an interruption. */
  const serverFor = (request?: MessageRequest): InputServer =>
    request?.kind === 'interrupt' ? { ...tab.server, find: undefined } : tab.server;
  const signInAgain = () => {
    signIn.server += 1;
    for (const command of commands) if (command.state === 'waiting') command.state = 'revoked';
  };
  const oneOf = <T>(rows: readonly T[]) => (rows.length ? rows[pick(rows.length)] : undefined);

  const steps: Record<string, () => void> = {
    send: () => {
      // Equal texts are ordinary: "yes", "continue".
      const text = box || (pick(3) ? `text-${presses + 1}` : 'continue');
      if (!composer(input, Date.now()).canSend) return;
      presses += 1;
      const id = `key-${presses}`;
      asked.add(id);
      for (const message of input.messages) if (message.inBox) takenBack.add(message.id);
      const after = input.conversation.at(-1)?.sequence ?? 0;
      box = '';
      const interrupt = {
        kind: 'interrupt',
        responseId: 'resp',
        turn: after,
        revision: 1,
      } as const;
      const request: MessageRequest = pick(3) ? { kind: 'message' } : interrupt;
      void sendMessage(tab.owner, serverFor(request), {
        id,
        text,
        box: true,
        request,
        from: { signIn: tab.owner.signIn(), after },
      });
    },
    press: () => {
      const message = oneOf(input.messages);
      if (!message) return;
      const { type } =
        oneOf(messageView(input, message, Date.now()).actions.filter(({ enabled }) => enabled)) ??
        {};
      if (type === 'asked') {
        asked.add(message.id);
        void continueMessage(tab.owner, serverFor(message.request), message.id);
      } else if (type === 'returned' && !box) {
        box = message.text;
        report({ type, id: message.id });
      } else if (type === 'discarded') {
        takenBack.add(message.id);
        report({ type, id: message.id });
      }
    },
    empty: () => {
      box = '';
      report({ type: 'emptied' });
    },
    remove: () => {
      const row = oneOf(input.queue);
      const command = commands.find(({ id }) => id === row?.commandId);
      if (!row || !command) return;
      const key = `change-${String(submissions.length)}-${String(pick(1_000_000))}`;
      report({ type: 'changed', key, commandId: row.commandId });
      const applied = command.state === 'waiting';
      if (applied) command.state = 'removed';
      report({
        type: 'change-answered',
        key,
        result: applied ? { state: 'applied' } : { state: 'refused' },
      });
      if (applied) takenBack.add(command.key);
    },
    elsewhere: () =>
      void admit(`elsewhere-${commands.length}`, pick(2) ? 'continue' : `other-${commands.length}`),
    run: () => {
      const command = waits(({ interrupts }) => interrupts) ?? waits(() => true);
      if (!command) return;
      command.state = 'ran';
      const sequence = conversation.length + 1;
      conversation.push({ sequence, text: command.text, commandId: command.id });
    },
    expire: () => {
      const command = waits(() => true);
      if (command) command.state = 'expired';
    },
    observe: () => refresh(),
    lateArrival: () => {
      try {
        late.shift()?.arrive();
      } catch {
        // It came after the response had ended. Nobody hears this answer any more.
      }
    },
    reopen,
    signInHere: () => {
      signInAgain();
      signIn.browser += 1;
      reopen();
    },
    signInElsewhere: signInAgain,
    time: () => void vi.setSystemTime(Date.now() + 2000),
  };
  const answer = () => {
    const next = oneOf(pending);
    pending = pending.filter((row) => row !== next);
    next?.answer();
  };
  // Answers are as frequent as everything else together.
  const rare = ['expire', 'signInHere', 'signInElsewhere', 'reopen'];
  const names = Object.keys(steps);
  return {
    step: async () => {
      let name = pick(2) ? 'answer' : names[pick(names.length)]!;
      if (rare.includes(name) && pick(2)) name = 'answer';
      if (name === 'answer') answer();
      else steps[name]!();
      for (let turn = 0; turn < 20; turn += 1) await Promise.resolve();
      return name;
    },
    look: () => ({
      input,
      page,
      commands,
      submissions,
      asked,
      takenBack,
      rekeyed,
      violations,
      waiting: pending.length,
      now: Date.now(),
    }),
  };
}

type Look = ReturnType<ReturnType<typeof world>['look']>;
const seeds = Array.from({ length: 300 }, (_, index) => index + 1);

/** Runs every sequence and gives what was before and after each step. */
async function everyStep(check: (before: Look, after: Look, story: () => string) => void) {
  for (const seed of seeds) {
    vi.setSystemTime(START);
    const { step, look } = world(seed);
    const path: string[] = [];
    for (let index = 0; index < 80; index += 1) {
      const before = look();
      path.push(await step());
      check(before, look(), () => `seed ${String(seed)}: ${path.join(', ')}`);
    }
  }
}

it('runs no message twice, whoever signs in and whatever arrives late', async () => {
  let ran = 0;
  let repeated = 0;
  await everyStep((_before, { commands, submissions }, story) => {
    const keys = commands.filter(({ state }) => state === 'ran').map(({ key }) => key);
    if (new Set(keys).size !== keys.length) expect.fail(story());
    ran = Math.max(ran, keys.length);
    repeated += submissions.length - new Set(submissions.map(({ key }) => key)).size;
  });
  // Otherwise the sequences would not have tried it.
  expect(ran).toBeGreaterThan(5);
  expect(repeated).toBeGreaterThan(100);
});

it('sends one message under one key and only after a press', async () => {
  let replaced = 0;
  await everyStep((_before, { submissions, asked, rekeyed, commands }, story) => {
    const texts = new Map<string, string>();
    for (const { key, text } of submissions) {
      const first = [...rekeyed].find(([, to]) => to === key)?.[0] ?? key;
      if (!asked.has(first) || (texts.get(key) ?? text) !== text) expect.fail(story());
      texts.set(key, text);
    }
    // Another key only if nothing was admitted, and nothing will be, under the first one.
    for (const { key, state } of commands)
      if (rekeyed.has(key) && (state === 'ran' || state === 'waiting'))
        expect.fail(`${key}. ${story()}`);
    replaced = Math.max(replaced, rekeyed.size);
  });
  expect(replaced).toBeGreaterThan(0);
});

it('loses no message', async () => {
  await everyStep((before, { input, commands, takenBack, rekeyed }, story) => {
    for (const { id: first, text, request, from, delivery } of before.input.messages) {
      const id = rekeyed.get(first) ?? first;
      if (input.messages.some((row) => row.id === id) || takenBack.has(first)) continue;
      const own = commands.filter(({ key }) => key === id).map((command) => command.id);
      if (delivery.phase === 'accepted') own.push(delivery.commandId);
      const shown = input.conversation.some(({ commandId }) => own.includes(commandId!));
      const ended = input.messages.some((row) => own.includes(row.id));
      const removed = commands.some(({ key, state }) => key === id && state === 'removed');
      if (shown || ended || removed) continue;
      // Nobody can ask about an interruption. Then its place and its text have to do.
      const next = input.conversation.find(({ sequence }) => sequence > from!.after);
      if (request?.kind !== 'interrupt' || next?.text !== text)
        expect.fail(`${id} is gone. ${story()}`);
    }
  });
});

it('says "Not sent" only about a message that the server never had', async () => {
  let refused = 0;
  await everyStep((_before, { input, commands }, story) => {
    for (const { id, delivery } of input.messages) {
      if (delivery.phase !== 'refused') continue;
      refused += 1;
      if (commands.some(({ key }) => key === id)) expect.fail(`${id}. ${story()}`);
    }
  });
  expect(refused).toBeGreaterThan(100);
});

it('never ends in a state without a way out', async () => {
  await everyStep((_before, { input, waiting, now }, story) => {
    const { canSend, because, retryAt, text } = composer(input, now);
    if (because === 'under-way' && !waiting) expect.fail(story());
    if (because === 'wait' && !(text && retryAt! > now)) expect.fail(story());
    if (!canSend && !because) expect.fail(story());
    for (const message of input.messages) {
      const { status, actions } = messageView(input, message, now);
      const settledByServer = ['sending', 'checking', 'accepted'].includes(message.delivery.phase);
      const free =
        message.inBox || actions.some(({ type, enabled }) => type === 'discarded' && enabled);
      if (!status || (!settledByServer && !free)) expect.fail(`${message.id}. ${story()}`);
      if (message.delivery.phase === 'checking' && !waiting) expect.fail(story());
    }
  });
});

it('is changed by a reload only where a request lost its page', async () => {
  const withoutPage = (message: InputMessage): InputMessage =>
    message.delivery.phase === 'sending' || message.delivery.phase === 'checking'
      ? { ...message, delivery: { phase: 'unconfirmed' } }
      : message;
  await everyStep((_before, { input }, story) => {
    const reloaded = restoredInput(JSON.parse(JSON.stringify(savedInput(input))));
    expect(reloaded.messages, story()).toEqual(input.messages.map(withoutPage));
    expect(reloaded.retryAt).toBe(input.retryAt);
    expect(reloaded.settled).toEqual(input.settled);
  });
});

it('changes no other message with an event about one', async () => {
  await everyStep((_before, { violations }, story) => {
    if (violations.length) expect.fail(`${violations.join('; ')}. ${story()}`);
  });
});
