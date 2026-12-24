import { afterEach, beforeEach, expect, it, vi } from 'vitest';
import { ApiError, TransportError } from '@cma/client';
import {
  changeInput,
  commandOf,
  composer,
  messageView,
  nextKey,
  noInput,
  onScreen,
  perhapsShown,
  restoredInput,
  savedInput,
  type Input,
  type InputEvent,
  type MessageRequest,
  type QueueChange,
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

const ends = {
  ran: 'ran',
  lost: 'uncertain',
  removed: 'removed',
  expired: 'expired',
  revoked: 'access',
} as const;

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
  /** Every text it has had. The server does not say which one a tab has not seen. */
  readonly texts: string[];
  revision: number;
  /** `lost`: it started, and nobody knows what it did. */
  state: 'waiting' | 'running' | 'ran' | 'lost' | 'removed' | 'expired' | 'revoked';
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
  /** Messages by their key or, if they came from elsewhere, by their command. */
  const takenBack = new Set<string>();
  /** The answers of the server to edits and removals, by key. */
  const changes = new Map<string, 'applied' | 'refused'>();
  /** Every command that this tab has known, because it follows those to their end. */
  const known = new Set<string>();
  /** The new key of a press whose first key was refused, by that first key. */
  const rekeyed = new Map<string, string>();
  let pending: Pending[] = [];
  let page = 0;
  let presses = 0;
  let box = '';
  let input: Input = noInput;
  const violations: string[] = [];

  const byKey = (key: string) =>
    commands.find((command) => command.key === key && command.signIn === signIn.server);
  /** `after` is the response that the message interrupts. It has to be the running one still. */
  const admit = (key: string, text: string, sentUnder = signIn.server, after?: number) => {
    // A request of an old sign-in is not admitted any more.
    if (sentUnder !== signIn.server) return undefined;
    const existing = byKey(key);
    if (existing) return existing;
    const interrupts = after !== undefined;
    if (interrupts && after !== conversation.length)
      throw new ApiError(409, 'Ended', 'response_interrupt_not_admitted');
    const id = `cmd-${commands.length + 1}`;
    const base = { id, key, signIn: sentUnder, interrupts, text, texts: [text] };
    const command: Command = { ...base, revision: 1, state: 'waiting' };
    commands.push(command);
    return command;
  };
  const rewrite = (command: Command, text: string) => {
    command.text = text;
    command.texts.push(text);
    command.revision += 1;
  };
  const waits = (matches: (command: Command) => boolean) =>
    commands.find((command) => command.state === 'waiting' && matches(command));

  const report = (event: InputEvent, from = page) => {
    if (from !== page) return;
    const before = input;
    input = changeInput(input, event, Date.now());
    for (const message of input.messages) known.add(commandOf(message) ?? '');
    for (const id of perhapsShown(before, input)) {
      const { request } = input.messages.find((message) => message.id === id)!;
      void checkMessage(tab.owner, serverFor(request), id);
    }
    // An answer can name the command of a message that the list has shown before.
    const about =
      'id' in event
        ? [
            event.id,
            nextKey(event.id),
            ...(event.type === 'answered' && event.result.state === 'accepted'
              ? [event.result.commandId]
              : []),
          ]
        : undefined;
    if (about === undefined || event.type === 'pressed') return;
    for (const message of before.messages)
      if (!about.includes(message.id) && !input.messages.includes(message))
        violations.push(`${event.type} of ${about.join()} changed ${message.id}`);
  };
  const readConversation = (from = page) =>
    report({ type: 'conversation', messages: [...conversation] }, from);
  const waitingRows = () =>
    commands
      .filter(({ state }) => state === 'waiting')
      .map(({ id, revision, text }) => {
        return { commandId: id, responseId: `resp-${id}`, revision, text };
      });
  /** Asks about every accepted message, in any order. */
  const readStatuses = (from = page) => {
    const asked = input.messages.flatMap(({ delivery }) =>
      delivery.phase === 'accepted' ? [delivery.commandId] : [],
    );
    while (asked.length) {
      const [commandId] = asked.splice(pick(asked.length), 1);
      const { state } = commands.find(({ id }) => id === commandId)!;
      if (state !== 'waiting' && state !== 'running')
        report({ type: 'ended', commandId: commandId!, outcome: ends[state] }, from);
    }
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
      ...(byKey(key) || late.some((request) => request.key === key)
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
      accountChanged: () => violations.push('The account never changes here'),
    };
    const server: InputServer = {
      check: () =>
        wait(() => {
          if (!pick(8)) throw new TypeError('Failed to fetch');
        }),
      find: ({ id }) =>
        wait(() => {
          if (!pick(4)) throw failure(id);
          return byKey(id)?.id;
        }),
      refresh: () =>
        wait(() => {
          if (!pick(5)) throw new TransportError('The connection was closed');
          readConversation(own);
        }),
      submit: async ({ id, text, request }, rekey) => {
        if (request.kind !== 'interrupt') return submit(id, text);
        try {
          return await submit(id, text, request.turn);
        } catch (error) {
          const code = error instanceof ApiError ? error.code : undefined;
          if (code !== 'response_interrupt_not_admitted') throw error;
        }
        // The response ended first, so the same press goes on as an ordinary message.
        const to = rekey({ kind: 'message' });
        rekeyed.set(id, to);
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
    queueRead = false;
    tab = openPage();
    readConversation();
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
  /** Only one list is read at a time, so a later one never comes first. */
  let queueRead = false;
  const readQueue = () => {
    if (queueRead) return;
    queueRead = true;
    const from = page;
    const rows = waitingRows();
    void wait(() => {
      queueRead = false;
      report({ type: 'queue', rows }, from);
    });
  };
  /** An edit or a removal. The answer can be lost, whether the server has done it or not. */
  const sendChange = ({ key, commandId, revision, text }: QueueChange) => {
    const from = page;
    const answered = (result: Extract<InputEvent, { type: 'change-answered' }>['result']) =>
      report({ type: 'change-answered', key, result }, from);
    const change = () => {
      const command = commands.find(({ id }) => id === commandId)!;
      const applies = command.state === 'waiting' && command.revision === revision;
      const result = changes.get(key) ?? (applies ? 'applied' : 'refused');
      if (!changes.has(key) && applies) {
        if (text === undefined) command.state = 'removed';
        else rewrite(command, text);
      }
      changes.set(key, result);
      return result;
    };
    const what = pick(4);
    if (what === 0) change();
    void wait(() => {
      if (what < 2) answered({ state: 'unconfirmed' });
      else answered({ state: change() });
    });
  };
  const oneOf = <T>(rows: readonly T[]) => (rows.length ? rows[pick(rows.length)] : undefined);

  const dismissed = (id: string) => {
    takenBack.add(id);
    takenBack.add(commandOf(input.messages.find((message) => message.id === id)!) ?? id);
  };
  const startChange = (text?: string) => {
    const row = oneOf(onScreen(input).waiting);
    if (!row) return;
    const key = `change-${String((changeCount += 1))}`;
    report({ type: 'changed', key, commandId: commandOf(row)!, text });
    const change = input.changes.find((next) => next.key === key);
    if (change) sendChange(change);
  };
  let changeCount = 0;
  const finish = () => {
    const command = commands.find(({ state }) => state === 'running');
    if (command) command.state = pick(3) ? 'ran' : 'lost';
  };

  const steps: Record<string, () => void> = {
    send: () => {
      // Equal texts are ordinary: "yes", "continue".
      const text = box || (pick(3) ? `text-${presses + 1}` : 'continue');
      if (!composer(input, Date.now()).canSend) return;
      presses += 1;
      const id = `key-${presses}`;
      asked.add(id);
      if (input.inBox !== undefined) dismissed(input.inBox);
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
        dismissed(message.id);
        report({ type, id: message.id });
      }
    },
    empty: () => {
      box = '';
      report({ type: 'emptied' });
    },
    edit: () => startChange(pick(3) ? `edited-${String(changeCount)}` : 'continue'),
    remove: () => startChange(),
    pressChange: () => {
      const change = oneOf(input.changes);
      if (!change) return;
      const before = input;
      if (pick(2)) report({ type: 'change-discarded', key: change.key });
      else report({ type: 'change-repeated', key: change.key });
      if (input !== before && input.changes.some(({ key }) => key === change.key))
        sendChange(change);
    },
    changeElsewhere: () => {
      const command = waits(() => true);
      if (!command) return;
      if (!pick(3)) command.state = 'removed';
      else rewrite(command, 'elsewhere');
    },
    elsewhere: () =>
      void admit(`elsewhere-${commands.length}`, pick(2) ? 'continue' : `other-${commands.length}`),
    run: () => {
      finish();
      const command = waits(({ interrupts }) => interrupts) ?? waits(() => true);
      if (!command) return;
      command.state = 'running';
      const sequence = conversation.length + 1;
      conversation.push({ sequence, text: command.text, commandId: command.id });
    },
    finish,
    expire: () => {
      const command = waits(() => true);
      if (command) command.state = 'expired';
    },
    readConversation: () => readConversation(),
    readQueue,
    readStatuses: () => readStatuses(),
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
      changes,
      known,
      violations,
      waiting: pending.length,
      now: Date.now(),
    }),
    /** Everything there is to know, in any order. */
    readAll: () => {
      const reads = [
        readConversation,
        readStatuses,
        () => report({ type: 'queue', rows: waitingRows() }),
      ];
      while (reads.length) reads.splice(pick(reads.length), 1)[0]!();
      // A message that the list has just named.
      readStatuses();
    },
  };
}

type Look = ReturnType<ReturnType<typeof world>['look']>;
const seeds = Array.from({ length: 300 }, (_, index) => index + 1);

/** Runs every sequence and gives what was before and after each step. */
async function everyStep(
  check: (before: Look, after: Look, story: () => string) => void,
  atTheEnd?: (last: Look, story: () => string) => void,
) {
  for (const seed of seeds) {
    vi.setSystemTime(START);
    const { step, look, readAll } = world(seed);
    const path: string[] = [];
    for (let index = 0; index < 160; index += 1) {
      const before = look();
      path.push(await step());
      check(before, look(), () => `seed ${String(seed)}: ${path.join(', ')}`);
    }
    readAll();
    atTheEnd?.(look(), () => `seed ${String(seed)}: ${path.join(', ')}, the end`);
  }
}
const nothing = () => undefined;
const started = ({ state }: Command) => state === 'running' || state === 'ran' || state === 'lost';

it('runs no message twice, whoever signs in and whatever arrives late', async () => {
  let ran = 0;
  let repeated = 0;
  await everyStep((_before, { commands, submissions }, story) => {
    const keys = commands.filter(started).map(({ key }) => key);
    if (new Set(keys).size !== keys.length) expect.fail(story());
    ran = Math.max(ran, keys.length);
    repeated += submissions.length - new Set(submissions.map(({ key }) => key)).size;
  });
  // Otherwise the sequences would not have tried it.
  expect(ran).toBeGreaterThan(3);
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
    for (const command of commands)
      if (rekeyed.has(command.key) && (started(command) || command.state === 'waiting'))
        expect.fail(`${command.key}. ${story()}`);
    replaced = Math.max(replaced, rekeyed.size);
  });
  expect(replaced).toBeGreaterThan(0);
});

it('loses no message', async () => {
  await everyStep((before, { input, commands, takenBack, rekeyed }, story) => {
    for (const message of before.input.messages) {
      const id = rekeyed.get(message.id) ?? message.id;
      if (input.messages.some((row) => row.id === id) || takenBack.has(message.id)) continue;
      const own = commands.filter((row) => row.key === id || row.id === commandOf(message));
      if (own.some(({ state }) => state === 'ran' || state === 'removed')) continue;
      if (input.messages.some((row) => own.some((command) => command.id === commandOf(row))))
        continue;
      expect.fail(`${id} is gone. ${story()}`);
    }
  });
});

it('comes to the truth, whatever was lost on the way and in whatever order it is read', async () => {
  const seen = new Set<string>();
  await everyStep(nothing, ({ input, commands, known, takenBack, changes }, story) => {
    const { waiting, others } = onScreen(input);
    const queue = commands.filter(({ state }) => state === 'waiting');
    expect(
      waiting.map((row) => [commandOf(row), row.text, row.waiting.revision]),
      story(),
    ).toEqual(queue.map(({ id, text, revision }) => [id, text, revision]));
    for (const { id, text, texts, state } of commands) {
      const records = input.messages.filter((message) => commandOf(message) === id);
      const notice = others.filter((message) => commandOf(message) === id);
      if (records.length > 1) expect.fail(`${id} is there twice. ${story()}`);
      if (!known.has(id) || state === 'waiting') continue;
      const hasNotice = ['lost', 'expired', 'revoked'].includes(state) && !takenBack.has(id);
      if (notice.length !== Number(hasNotice)) expect.fail(`${id} is ${state}. ${story()}`);
      // The conversation shows the last text. Without it, the tab has the last one that it read.
      const right = state === 'lost' || state === 'running' ? [text] : texts;
      if (records.some((message) => !right.includes(message.text)))
        expect.fail(`${id} has another text. ${story()}`);
      if (hasNotice) seen.add(state);
    }
    // An edit or a removal is only open while its message is.
    for (const { key, commandId, text, phase } of input.changes) {
      if (phase === 'sending') continue;
      const { state, text: last } = commands.find(({ id }) => id === commandId)!;
      if (state !== 'waiting' && (text === undefined || phase === 'unconfirmed'))
        expect.fail(`${key} is ${phase}. ${story()}`);
      // Another tab can have changed the text once more, and then this edit is as good as refused.
      if (phase === 'refused' && changes.get(key) === 'applied' && text === last)
        expect.fail(`${key}. ${story()}`);
    }
  });
  expect([...seen].sort()).toEqual(['expired', 'lost', 'revoked']);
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
        message.id === input.inBox ||
        actions.some(({ type, enabled }) => type === 'discarded' && enabled);
      if (!status || (!settledByServer && !free)) expect.fail(`${message.id}. ${story()}`);
      if (message.delivery.phase === 'checking' && !waiting) expect.fail(story());
    }
  });
});

it('is changed by a reload only where a request lost its page', async () => {
  const underWay = ['sending', 'checking'];
  await everyStep((_before, { input }, story) => {
    const reloaded = restoredInput(JSON.parse(JSON.stringify(savedInput(input))));
    const expected = input.messages.map((message) =>
      underWay.includes(message.delivery.phase)
        ? { ...message, delivery: { ...message.delivery, phase: 'unconfirmed' } }
        : message,
    );
    expect(reloaded.messages, story()).toMatchObject(
      expected.map(({ delivery: { phase }, ...message }) => ({ ...message, delivery: { phase } })),
    );
    expect(onScreen(reloaded).waiting).toEqual(onScreen(input).waiting);
    expect(reloaded.changes.filter(({ key }) => !isSending(input, key))).toEqual(
      input.changes.filter(({ phase }) => phase !== 'sending'),
    );
    for (const { key, text } of input.changes)
      if (text !== undefined && !reloaded.changes.some((change) => change.key === key))
        if (!input.messages.some((message) => message.text === text)) expect.fail(story());
    for (const field of ['retryAt', 'inBox', 'settled'] as const)
      expect(reloaded[field]).toEqual(input[field]);
  });
});
const isSending = ({ changes }: Input, key: string) =>
  changes.some((change) => change.key === key && change.phase === 'sending');

it('changes no other message with an event about one', async () => {
  await everyStep((_before, { violations }, story) => {
    if (violations.length) expect.fail(`${violations.join('; ')}. ${story()}`);
  });
});
