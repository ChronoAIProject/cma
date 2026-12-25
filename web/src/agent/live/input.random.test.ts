import { afterEach, beforeEach, expect, it, vi } from 'vitest';
import { ApiError, TransportError, type V2CommandStatus } from '@cma/client';
import {
  changeActions,
  changeInput,
  commandOf,
  composer,
  isOpen,
  messageView,
  nextKey,
  noInput,
  onScreen,
  perhapsListed,
  perhapsShown,
  restoredInput,
  savedInput,
  textOf,
  type Input,
  type InputEvent,
  type InputMessage,
  type MessageRequest,
  type OwnMessage,
  type QueueChange,
  type SavedInput,
  type ShownMessage,
} from './input';
import { changeMessage, repeatChange, type ChangeServer } from './changeDelivery';
import {
  askForEnd,
  checkMessage,
  continueMessage,
  sendMessage,
  statusEvent,
  type InputOwner,
  type InputServer,
  type StatusServer,
} from './inputDelivery';
import { InputStore } from './InputStore';
import { random } from './random.fixture';

/** Long enough for a page to do everything that it can do without another answer. */
async function quiet() {
  for (let turn = 0; turn < 20; turn += 1) await Promise.resolve();
}

const failed = (failure: string) => ({ status: 'failed', failure });
/** What the server says about a command. */
const statuses: Record<Command['state'], object> = {
  waiting: { status: 'queued' },
  running: { status: 'in_progress', delivery: 'execution_observed' },
  parked: { status: 'in_progress', delivery: 'dispatch_fenced', review_required: true },
  ran: { status: 'completed', delivery: 'execution_observed' },
  lost: failed('runtime_lost'),
  removed: { status: 'cancelled', turn_sequence: null },
  expired: failed('queue_timeout'),
  revoked: failed('authority_revoked'),
};
const statusOf = ({ state }: Command) =>
  ({ failure: null, delivery: null, ...statuses[state] }) as unknown as V2CommandStatus;

const noticeOf = ({ delivery }: InputMessage) =>
  delivery.phase === 'accepted' ? delivery.notice : delivery.phase;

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
  /**
   * `parked`: the Agent has it, so the conversation of the server shows it, and the server stopped
   * there until somebody looks at it. `lost`: nobody knows what it did.
   */
  state: 'waiting' | 'running' | 'parked' | 'ran' | 'lost' | 'removed' | 'expired' | 'revoked';
  /**
   * Its status says for as long as it is parked that somebody has to look at it, but the list of
   * the reviews never names it. The server asks one thing more there.
   */
  readonly unlisted: boolean;
}
/** A request of a page that has no answer yet. It is answered by a later step or never. */
interface Pending {
  readonly page: number;
  readonly answer: () => void;
  /** The page goes away, so the browser lets it fail. */
  readonly cutOff: () => void;
}

/**
 * A tab, the server behind it, and other tabs and browsers of the same person. Requests can
 * be answered late, never, or arrive after the page gave up. The server keeps its keys per
 * sign-in, as the real one does.
 *
 * The state, its record and the way of every message, edit and question are the real code. These
 * parts of the page are played here, so a fault in them stays unseen:
 * - When the page asks for the list, the reviews and what became of a message (`sentMessages.ts`,
 *   `queueWatch.ts`). Here that comes at any moment. A question that never goes out, or too often,
 *   is found in `sentMessages.test.ts`, `messages.test.ts` and `queueWatch.test.ts`.
 * - The message after an interruption that came too late (`messageServer.ts`).
 * - The message box and its draft (`useMessageBox.ts`), and which button calls what (`messages.ts`).
 *   The rows in `inputRows.fixture.ts` have them.
 * - The storage of the browser. It never refuses here, and holds no record of an earlier version
 *   (`savedMessages.ts`).
 */
function world(pick: ReturnType<typeof random>) {
  const signIn = { server: 1, browser: 1 };
  const commands: Command[] = [];
  const conversation: ShownMessage[] = [];
  const submissions: { readonly key: string; readonly text: string; readonly page: number }[] = [];
  const late: { readonly key: string; readonly arrive: () => void }[] = [];
  const asked = new Set<string>();
  /** Messages by their key or, if they came from elsewhere, by their command. */
  const takenBack = new Set<string>();
  /** Dismissed because nobody could read what became of them. The server can name them again. */
  const hidden = new Set<string>();
  /** The answers of the server to edits and removals, by key. */
  const changes = new Map<string, 'applied' | 'refused'>();
  /** Every command that this tab has known, because it follows those to their end. */
  const known = new Set<string>();
  /** The commands that this tab has asked to remove. */
  const removals = new Set<string>();
  /** The commands that this tab knew at each press, by the key of that press. */
  const knownBefore = new Map<string, ReadonlySet<string | undefined>>();
  /**
   * The commands that this tab knew when it asked for a key and the server did not know that key. A
   * person's question is left out: right after it, the request goes out once more. So is the command
   * with this very key: after a new sign-in the server says wrongly that it is not known.
   */
  const deniedFor = new Map<string, ReadonlySet<string | undefined>>();
  /** The keys that the server did not know although it had a command of an earlier sign-in for them. */
  const disowned = new Set<string>();
  /** Whether the last step has brought the list. */
  let listed = false;
  /** The key under which the server has told this tab about a command, unless that is put away. */
  const told = new Map<string, string>();
  /** What the conversation showed when the page took it for an interruption, by key. */
  const taken = new Map<string, { readonly command: string; readonly text: string }>();
  /** The new key of a press whose first key was refused, by that first key. */
  const rekeyed = new Map<string, string>();
  let pending: Pending[] = [];
  let page = 0;
  let presses = 0;
  let box = '';
  /** A page that goes away may put a text into the box and not get to save it any more. */
  let leaving = false;
  let unsavedBox = false;
  /** Whether this person may read the Agent now, and how many questions about messages are open. */
  let access = true;
  let questions = 0;
  /** The messages that the page asks about by itself now. Nothing on the screen says so. */
  let asking: readonly string[] = [];
  /** What the browser keeps for this tab. */
  let saved = JSON.stringify(savedInput(noInput));
  let input: Input = noInput;
  const violations: string[] = [];
  /** Messages that left the page although nobody said what became of them. */
  const vanished: string[] = [];
  /** Commands whose end the server has told this tab while it knew them. */
  const over = new Set<string>();

  const knownNow = () =>
    new Set([...input.messages.map(commandOf), ...input.settled.map(({ commandId }) => commandId)]);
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
    const unlisted = pick(3) === 0;
    const command: Command = { ...base, revision: 1, state: 'waiting', unlisted };
    commands.push(command);
    return command;
  };
  const admitted = (admission: () => Command | undefined) => {
    try {
      return { command: admission() };
    } catch (refusal) {
      return { refusal: refusal as Error };
    }
  };
  const rewrite = (command: Command, text: string) => {
    command.text = text;
    command.texts.push(text);
    command.revision += 1;
  };
  const waits = (matches: (command: Command) => boolean) =>
    commands.find((command) => command.state === 'waiting' && matches(command));

  const removedBy = (event: InputEvent, before: Input) =>
    event.type === 'change-answered' && event.result.state === 'applied'
      ? before.changes.find(({ key, text }) => key === event.key && text === undefined)?.commandId
      : undefined;
  /**
   * The command that the page takes for an interruption without an answer. It is the one guess of
   * the page: the very next message with the same text, unless the page knew it before the press.
   */
  const guessed = (before: Input, id: string) => {
    const message = before.messages.find((row) => row.id === id) as OwnMessage | undefined;
    if (message?.request?.kind !== 'interrupt') return undefined;
    const { text, from } = message;
    const next = input.conversation.find(({ sequence }) => sequence > (from?.after ?? Infinity));
    if (!next || next.text !== text || knownBefore.get(id)?.has(next.commandId)) return undefined;
    return next.commandId;
  };
  /** A message leaves the page with an end that the server told, or with a press on its row. */
  const mayLeave = (message: InputMessage, event: InputEvent, before: Input) => {
    const { id } = message;
    const command = commandOf(message);
    if (event.type === 'ended') return event.commandId === command;
    if (event.type === 'change-answered')
      return command !== undefined && removedBy(event, before) === command;
    if (event.type === 'discarded') return event.id === id;
    if (event.type === 'pressed') return before.inBox === id;
    if (event.type === 'answered' && event.result.state === 'accepted') {
      const { commandId } = event.result;
      return event.id === id && commandId !== undefined && over.has(commandId);
    }
    if (event.type === 'conversation' && message.delivery.phase === 'ended')
      return event.messages.some(({ commandId }) => commandId === command);
    return guessed(before, id) !== undefined;
  };
  /** The text of an edit leaves the page if the message has it, or if it stands in another place. */
  const mayGo = ({ key, commandId, text }: QueueChange, event: InputEvent) => {
    if (text === undefined) return true;
    if (event.type === 'change-discarded') return event.key === key;
    if (event.type === 'changed') return event.commandId === commandId && event.text === text;
    if (event.type === 'change-answered' && event.key === key)
      return event.result.state === 'applied';
    const message = input.messages.find((row) => commandOf(row) === commandId);
    const shown = input.conversation.find((row) => row.commandId === commandId);
    return text === shown?.text || (message !== undefined && textOf(input, message) === text);
  };
  const isHere = (message: InputMessage) =>
    input.messages.some(
      (row) =>
        [message.id, nextKey(message.id)].includes(row.id) ||
        (commandOf(row) !== undefined && commandOf(row) === commandOf(message)),
    );

  const report = (event: InputEvent, from = page) => {
    if (from !== page) return;
    const before = input;
    tab.store.report(event);
    noted(event, before);
  };
  const noted = (event: InputEvent, before: Input) => {
    input = tab.store.state();
    if (event.type === 'answered' && event.result.state === 'accepted')
      told.set(event.result.commandId!, event.id);
    for (const change of before.changes)
      if (!input.changes.some(({ key }) => key === change.key) && !mayGo(change, event))
        vanished.push(`${event.type} took the edit “${change.text!}”`);
    const ended = event.type === 'ended' ? event.commandId : removedBy(event, before);
    if (before.messages.some((message) => ended !== undefined && commandOf(message) === ended))
      over.add(ended!);
    for (const message of before.messages)
      if (!isHere(message) && !mayLeave(message, event, before))
        vanished.push(`${event.type} took ${message.id} (${message.delivery.phase})`);
    // Named again by the server, a dismissed message is followed to its end again.
    for (const { id } of input.messages)
      if (!before.messages.some((row) => row.id === id)) hidden.delete(id);
    for (const message of input.messages) known.add(commandOf(message) ?? '');
    const takenNow = new Set<string>();
    for (const { id, text, delivery } of before.messages) {
      const command = 'commandId' in delivery ? undefined : guessed(before, id);
      const now = input.messages.find((message) => message.id === id);
      if (command === undefined || (now && commandOf(now) !== command)) continue;
      taken.set(id, { command, text });
      takenNow.add(id);
    }
    listed ||= event.type === 'queue';
    const mayBeListed = event.type === 'queue' ? perhapsListed(input) : [];
    for (const id of [...perhapsShown(before, input), ...mayBeListed]) {
      const { request } = input.messages.find((message) => message.id === id)!;
      ask(id, request);
    }
    // The list can have shown the message before under its command, which is its name there.
    const about =
      'id' in event
        ? [
            event.id,
            nextKey(event.id),
            guessed(before, event.id),
            ...(event.type === 'answered' && event.result.state === 'accepted'
              ? [event.result.commandId]
              : []),
          ]
        : undefined;
    if ('commandId' in event && (event.type === 'ended' || event.type === 'observed'))
      for (const message of before.messages)
        if (commandOf(message) !== event.commandId && !input.messages.includes(message))
          violations.push(`${event.type} of ${event.commandId} changed ${message.id}`);
    if (about === undefined) return;
    // What the person puts away with this event: its row, or the text that was back in the box.
    const inBox = event.type === 'pressed' && event.box ? before.inBox : undefined;
    const putAway = before.messages.find(
      ({ id }) => id === (event.type === 'discarded' ? about[0] : inBox),
    );
    if (event.type === 'pressed') about.push(putAway?.id);
    // An interruption leaves the text in the conversation to another message with the same words, as
    // long as that one can have it. The answer about that one then settles both, each with its own.
    const same = before.messages.find(({ id }) => id === about[0])?.text;
    const settledToo = ({ id, text }: InputMessage) => {
      const command = commands.find((row) => row.id === taken.get(id)?.command);
      const isRight = command?.key === id || !command?.key.startsWith('key-');
      return event.type === 'answered' && text === same && takenNow.has(id) && isRight;
    };
    // The server can have named that command before. Its row goes, and the interruption says the same.
    const passedOn = (row: InputMessage) => {
      const owner = before.messages.find(
        ({ id }) => id !== row.id && taken.get(id)?.command === row.id,
      );
      const now = input.messages.find(({ id }) => id === owner?.id);
      return owner && now && settledToo(owner) && noticeOf(now) === noticeOf(row);
    };
    // Nobody can tell two equal ones apart any more after one of them was put away without an answer.
    // The page notes that at an interruption, and nothing else of it may change.
    const inTheAir = ['unconfirmed', 'unknown'].includes(putAway?.delivery.phase ?? '');
    const marked = (message: InputMessage) => {
      if (!inTheAir || message.request?.kind !== 'interrupt') return false;
      const now = input.messages.find(({ id }) => id === message.id);
      const noted = (row: InputMessage) => JSON.stringify({ ...row, doubled: true });
      return message.text === putAway?.text && now !== undefined && noted(now) === noted(message);
    };
    const isMeant = (message: InputMessage) =>
      about.includes(message.id) || settledToo(message) || passedOn(message) || marked(message);
    const changed = before.messages.filter((row) => !input.messages.includes(row));
    for (const message of changed)
      if (!isMeant(message))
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
  const accepted = () =>
    input.messages.flatMap(({ delivery }) =>
      delivery.phase === 'accepted' ? [delivery.commandId] : [],
    );
  const commandWith = (wanted: string) => commands.find(({ id }) => id === wanted)!;
  /** What the server says about every accepted message, in any order. */
  const readStatuses = () => {
    const asked = accepted();
    while (asked.length) {
      const [commandId] = asked.splice(pick(asked.length), 1);
      report(statusEvent(commandId!, statusOf(commandWith(commandId!))));
    }
  };
  /** The same as a page does it. An answer can come late or never, and access can be gone. */
  const askAbout = (commandId: string, pressed = false) => {
    questions += 1;
    void askForEnd(tab.owner, tab.statuses, commandId, pressed).then(() => (questions -= 1));
  };
  const reviews = () =>
    commands.filter(({ state, unlisted }) => state === 'parked' && !unlisted).map(({ id }) => id);
  const reportReviews = (ids = reviews(), from = page) => {
    for (const commandId of ids) report({ type: 'observed', commandId, notice: 'review' }, from);
  };
  const wait = <T>(answer: () => T, onCutOff?: () => void) => {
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
        cutOff: () => {
          onCutOff?.();
          reject(new TransportError('Failed to fetch'));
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
      // Only a key that has no message, and cannot get one any more, is refused for certain. Left
      // out here: the first request can still be on its way when the second one is refused.
      ...(byKey(key) || late.some((request) => request.key === key)
        ? []
        : [
            new ApiError(503, 'Paused', 'admission_paused', undefined, 3000),
            // The text is checked before the key, and by itself (`text_input` in v2/parse.rs). So a
            // text that was admitted once, under whatever sign-in, is never wrong later.
            ...(commands.some((command) => command.key === key)
              ? []
              : [new ApiError(422, 'Invalid', 'invalid_response_input')]),
          ]),
    ];
    return refusals[pick(refusals.length)]!;
  };

  const openPage = () => {
    const own = page;
    const records = {
      read: () => JSON.parse(saved) as SavedInput,
      write: (next: SavedInput) => void (saved = JSON.stringify(next)),
    };
    const store = new InputStore(
      records,
      () => `sign-in-${signIn.browser}`,
      (text) => {
        if (own !== page || box) return false;
        box = text;
        unsavedBox = leaving && !pick(2);
        return true;
      },
    );
    const owner: InputOwner = {
      state: store.state,
      request: (press) => {
        const before = input;
        const taken = store.request(press);
        if (taken) noted(press, before);
        return taken;
      },
      report: (event) => report(event, own),
      signIn: store.signIn,
      restore: store.restore,
      accountChanged: () => violations.push('The account never changes here'),
    };
    const statuses: StatusServer = {
      check: () =>
        wait(() => {
          if (!pick(8)) throw new TypeError('Failed to fetch');
        }),
      status: (id) => {
        // The list of the reviews is another question, so one answer can be older than the other.
        const early = statusOf(commandWith(id));
        return wait(() => {
          if (!pick(6)) throw new ApiError(503, 'Unavailable', 'response_unavailable');
          if (!access) throw new ApiError(404, 'Not found', 'response_not_found');
          return pick(3) ? statusOf(commandWith(id)) : early;
        });
      },
      readable: () => wait(() => access),
    };
    const lookUp = (id: string, byItself = false) => {
      const before = knownNow();
      return wait(() => {
        if (!pick(4)) throw failure(id);
        const command = byKey(id);
        if (!command && byItself) {
          const isOwn = (known: string | undefined) =>
            commands.some((row) => row.id === known && row.key === id);
          const others = [...before].filter((known) => !isOwn(known));
          deniedFor.set(id, new Set([...(deniedFor.get(id) ?? []), ...others]));
          // Under the same sign-in the server finds it.
          if (commands.some(({ key }) => key === id)) disowned.add(id);
        }
        return command?.id;
      });
    };
    const server: InputServer = {
      check: () =>
        wait(() => {
          if (!pick(8)) throw new TypeError('Failed to fetch');
        }),
      find: ({ id }) => {
        const { delivery } = input.messages.find((message) => message.id === id)!;
        return lookUp(id, delivery.phase === 'checking' && delivery.automatic);
      },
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
        const to = await rekey({ kind: 'message' });
        rekeyed.set(id, to);
        return submit(to, text);
      },
    };
    const submit = (id: string, text: string, after?: number) => {
      submissions.push({ key: id, text, page: own });
      const sentUnder = signIn.server;
      // The server can have the message long before its answer is here.
      const taken = pick(2) ? admitted(() => admit(id, text, sentUnder, after)) : undefined;
      const arrivesLater = () =>
        void late.push({ key: id, arrive: () => admit(id, text, sentUnder, after) });
      const cutOff = () => {
        if (!taken && pick(2)) arrivesLater();
      };
      return wait(() => {
        const what = pick(5);
        if (what === 0) {
          // The page gives up, but the request is still on its way.
          arrivesLater();
          throw new TransportError('The connection was closed');
        }
        // Every refusal that the page takes for certain comes before the message is taken.
        if (what === 1)
          throw taken?.command ? new TransportError('The connection was closed') : failure(id);
        if (taken?.refusal) throw taken.refusal;
        const command = taken?.command ?? admit(id, text, sentUnder, after);
        if (what === 2 || !command) throw new TransportError('The connection was closed');
        return { commandId: command.id };
      }, cutOff);
    };
    const changing: ChangeServer = {
      check: () =>
        wait(() => {
          if (!pick(4)) throw new TypeError('Failed to fetch');
        }),
      change: ({ key, commandId, revision, text }) => {
        const command = commands.find(({ id }) => id === commandId)!;
        const apply = () => {
          const applies = command.state === 'waiting' && command.revision === revision;
          const result = changes.get(key) ?? (applies ? 'applied' : 'refused');
          if (!changes.has(key) && applies) {
            if (text === undefined) command.state = 'removed';
            else rewrite(command, text);
          }
          changes.set(key, result);
          return result;
        };
        // The server can have done it long before its answer is here.
        const early = pick(3) ? undefined : apply();
        return wait(() => {
          const what = pick(4);
          if (what === 0) throw new TransportError('The connection was closed');
          if (what === 1 && !early)
            throw new ApiError(429, 'Busy', 'rate_limited', undefined, pick(2) ? 3000 : undefined);
          const result = early ?? apply();
          if (what === 2) throw new TransportError('The connection was closed');
          const refusal =
            text === undefined
              ? 'queued_response_cancellation_not_admitted'
              : 'queued_input_not_admitted';
          if (result === 'refused') throw new ApiError(409, 'Conflict', refusal);
          return revision + 1;
        });
      },
    };
    return { store, owner, server, statuses, lookUp, changing };
  };
  let tab = openPage();
  const reopen = () => {
    tab.store.close();
    page += 1;
    pending = [];
    questions = 0;
    asking = [];
    const { messages } = input;
    const texts = input.changes.filter(({ text }) => text !== undefined);
    leaving = false;
    tab = openPage();
    input = tab.store.state();
    for (const message of messages)
      if (!isHere(message)) vanished.push(`a reload took ${message.id}`);
    for (const { key, text } of texts)
      if (
        !input.changes.some((change) => change.key === key) &&
        !input.messages.some((message) => message.text === text)
      )
        vanished.push(`a reload took the edit “${text!}”`);
    queueRead = false;
    if (unsavedBox) box = '';
    unsavedBox = false;
    // The page looks at its message box first.
    if (!box) report({ type: 'emptied' });
    readConversation();
    for (const { id, request, delivery } of input.messages)
      if (delivery.phase === 'unconfirmed') ask(id, request);
  };
  /** The browser lets everything under way fail, and the page before still handles that. */
  const cutOff = async () => {
    leaving = true;
    while (pending.length > 0) {
      for (const request of pending.splice(0)) request.cutOff();
      await quiet();
    }
    reopen();
  };
  /** The page asks by itself. A failure says nothing about the message. */
  const ask = (id: string, request?: MessageRequest) => {
    const { owner, server, lookUp } = tab;
    const find = request?.kind === 'interrupt' ? undefined : () => lookUp(id, true);
    const own = page;
    asking = [...asking, id];
    const ended = () => {
      if (own === page) asking = asking.filter((_, index) => index !== asking.indexOf(id));
    };
    checkMessage(owner, { ...server, find }, id).then(ended, ended);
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
    wait(() => {
      queueRead = false;
      report({ type: 'queue', rows }, from);
    }).catch(() => undefined);
  };
  const oneOf = <T>(rows: readonly T[]) => (rows.length ? rows[pick(rows.length)] : undefined);

  const dismissed = (id: string) => {
    const command = commandOf(input.messages.find((message) => message.id === id)!) ?? id;
    takenBack.add(id);
    takenBack.add(command);
    told.delete(command);
  };
  const startChange = (text?: string) => {
    const row = oneOf(onScreen(input).waiting);
    if (!row) return;
    submitChange(commandOf(row)!, text);
  };
  const submitChange = (commandId: string, text?: string) => {
    const pressed = { key: nextChange(), commandId, text };
    const answered = changeMessage(tab.owner, tab.changing, pressed);
    if (answered && text === undefined) removals.add(commandId);
  };
  const nextChange = () => `change-${String((changeCount += 1))}`;
  let changeCount = 0;
  const finish = (command = commands.find(({ state }) => state === 'running')) => {
    if (command) command.state = pick(3) ? 'ran' : 'lost';
  };
  const isShown = ({ id }: Command) => conversation.some(({ commandId }) => commandId === id);
  const show = ({ id, text }: Command) =>
    void conversation.push({ sequence: conversation.length + 1, text, commandId: id });
  /**
   * The server looks only into a message that it has handed to the Agent, and it writes that and the
   * text in the conversation at once (`bind_command_dispatch` in agent_io/binding.rs). So nothing is
   * in review that the conversation does not have. A page can hear of the review first.
   */
  const toReview = (command: Command) => {
    if (!isShown(command)) show(command);
    command.state = 'parked';
  };

  const steps: Record<string, () => void | Promise<void>> = {
    send: () => {
      // Equal texts are ordinary: "yes", "continue". And whoever interrupts and gets no answer often
      // does the same once more.
      const words = pick(3) ? `text-${presses + 1}` : 'continue';
      const unheard = input.messages.find(
        ({ request, delivery }) =>
          request?.kind === 'interrupt' && delivery.phase === 'unconfirmed',
      );
      const again = !box && presses % 2 === 0 ? unheard?.text : undefined;
      const text = box || (again ?? words);
      if (!composer(input, Date.now()).canSend) return;
      presses += 1;
      const id = `key-${presses}`;
      asked.add(id);
      if (input.inBox !== undefined) {
        const boxed = input.messages.find((message) => message.id === input.inBox)!;
        if (textOf(input, boxed) !== text) violations.push(`${boxed.id} is not what is in the box`);
        dismissed(input.inBox);
      }
      const after = input.conversation.at(-1)?.sequence ?? 0;
      box = '';
      const interrupt = {
        kind: 'interrupt',
        responseId: 'resp',
        turn: after,
        revision: 1,
      } as const;
      const ordinary = pick(3) > 0 && again === undefined;
      const request: MessageRequest = ordinary ? { kind: 'message' } : interrupt;
      knownBefore.set(id, knownNow());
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
        box = textOf(input, message);
        report({ type, id: message.id });
      } else if (type === 'discarded') {
        const { delivery } = message;
        if (delivery.phase === 'accepted' && delivery.notice === 'unknown') {
          hidden.add(message.id);
          known.delete(delivery.commandId);
        } else dismissed(message.id);
        report({ type, id: message.id });
      } else if (type === 'status') askAbout(commandOf(message)!, true);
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
      if (pick(2)) report({ type: 'change-discarded', key: change.key });
      else void repeatChange(tab.owner, tab.changing, change.key, nextChange());
    },
    changeElsewhere: () => {
      const command = waits(() => true);
      if (!command) return;
      if (!pick(3)) command.state = 'removed';
      else rewrite(command, 'elsewhere');
    },
    /** Another tab sends the text of an interruption that has no answer here. */
    sameElsewhere: () => {
      const message = input.messages.find(
        ({ request, delivery }) =>
          request?.kind === 'interrupt' && delivery.phase === 'unconfirmed',
      );
      if (message) admit(`elsewhere-${commands.length}`, message.text);
    },
    /** The same for a message that the page can ask about, and the list names that text at once. */
    listedElsewhere: () => {
      const message = input.messages.find(
        ({ request, delivery }) =>
          request && request.kind !== 'interrupt' && delivery.phase === 'unconfirmed',
      );
      if (!message || queueRead) return;
      admit(`elsewhere-${commands.length}`, message.text);
      report({ type: 'queue', rows: waitingRows() });
    },
    elsewhere: () =>
      void admit(`elsewhere-${commands.length}`, pick(2) ? 'continue' : `other-${commands.length}`),
    run: () => {
      finish();
      const command = waits(({ interrupts }) => interrupts) ?? waits(() => true);
      if (!command) return;
      command.state = 'running';
      show(command);
    },
    /**
     * The Agent takes a message whose answer this tab has lost, and right after that the person signs
     * in with another browser. From then on the server does not find the message under its key.
     */
    runUnheard: () => {
      const command = waits(({ interrupts }) => interrupts) ?? waits(() => true);
      const unheard = input.messages.some(
        ({ id, delivery }) => id === command?.key && delivery.phase === 'unconfirmed',
      );
      if (!unheard) return;
      void steps.run!();
      signInAgain();
    },
    finish: () => finish(),
    /**
     * The list names a message whose answer is not here yet. It expires, and the person puts it away
     * as one from elsewhere.
     */
    dismissUnheard: () => {
      const command = waits(({ key }) =>
        input.messages.some(
          ({ id, delivery }) => id === key && /^(sending|unconfirmed)$/.test(delivery.phase),
        ),
      );
      if (!command || queueRead || !access) return;
      report({ type: 'queue', rows: waitingRows() });
      command.state = 'expired';
      report(statusEvent(command.id, statusOf(command)));
      const row = onScreen(input).others.find((message) => commandOf(message) === command.id);
      if (!row || row.request) return;
      dismissed(row.id);
      report({ type: 'discarded', id: row.id });
    },
    /** The Agent takes a message whose edit or removal has no answer yet. */
    parkChanged: () => {
      const open = input.changes.filter(({ phase }) => /^(sending|unconfirmed)$/.test(phase));
      const command = waits(({ id }) => open.some(({ commandId }) => commandId === id));
      if (command) toReview(command);
    },
    park: () => {
      const command = oneOf(commands.filter(({ state }) => /^(waiting|running)$/.test(state)));
      if (command) toReview(command);
    },
    settleReview: () => {
      const command = oneOf(commands.filter(({ state }) => state === 'parked'));
      if (command) finish(command);
    },
    readReviews: () => {
      const from = page;
      const rows = reviews();
      wait(() => reportReviews(rows, from)).catch(() => undefined);
    },
    /** Not in the middle of a question, because then the server would contradict itself. */
    access: () => {
      if (!access || questions === 0) access = !access;
    },
    expire: () => {
      const command = waits(() => true);
      if (command) command.state = 'expired';
    },
    readConversation: () => readConversation(),
    readQueue,
    askStatuses: () => accepted().forEach((commandId) => askAbout(commandId)),
    lateArrival: () => {
      try {
        late.shift()?.arrive();
      } catch {
        // It came after the response had ended. Nobody hears this answer any more.
      }
    },
    reopen,
    cutOff,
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
  const rare = ['expire', 'signInHere', 'signInElsewhere', 'reopen', 'cutOff'];
  const names = Object.keys(steps);
  /** Answers are as frequent as everything else together. */
  const any = () => {
    const name = pick(2) ? 'answer' : names[pick(names.length)]!;
    return rare.includes(name) && pick(2) ? 'answer' : name;
  };
  return {
    step: async (name = any()) => {
      listed = false;
      if (name === 'answer') answer();
      else await steps[name]!();
      await quiet();
      return name;
    },
    look: () => ({
      input,
      saved,
      page,
      signIn: signIn.server,
      commands,
      submissions,
      asked,
      asking,
      takenBack,
      hidden,
      rekeyed,
      removals,
      changes,
      known,
      knownBefore,
      deniedFor,
      disowned,
      listed,
      told,
      taken,
      violations,
      vanished,
      waiting: pending.length,
      now: Date.now(),
    }),
    /** Everything there is to know, in any order. */
    readAll: () => {
      const reads = [
        readConversation,
        readStatuses,
        reportReviews,
        () => report({ type: 'queue', rows: waitingRows() }),
      ];
      while (reads.length) reads.splice(pick(reads.length), 1)[0]!();
      // Messages that a list has just named.
      readStatuses();
    },
  };
}

type Look = ReturnType<ReturnType<typeof world>['look']>;
const seeds = Array.from({ length: 300 }, (_, index) => index + 1);

/** Steps that often lead to what random ones hardly ever reach. */
interface Opening {
  readonly steps: readonly string[];
  readonly stands: (look: Look) => boolean;
}
/**
 * The Agent has a message whose edit or removal has no answer or was refused, and the page hears of
 * the message before it reads the conversation.
 */
const withChange = (
  change: 'edit' | 'remove',
  wanted: QueueChange['phase'],
  notice: 'review' | 'unknown',
): Opening => ({
  steps: [
    ...['elsewhere', 'readQueue', 'answer', change, 'answer', 'answer'],
    ...['park', 'readQueue', 'answer', 'askStatuses', 'answer', 'answer'],
  ],
  stands: ({ input }) =>
    input.changes.some(
      ({ commandId, phase, text }) =>
        phase === wanted &&
        (text === undefined) === (change === 'remove') &&
        input.messages.some((row) => commandOf(row) === commandId && noticeOf(row) === notice),
    ),
});
/** The message whose request is on its way for the second time. */
const sentAgain = ({ input, submissions }: Look) =>
  input.messages.find(
    ({ id, delivery }) =>
      delivery.phase === 'sending' && submissions.filter(({ key }) => key === id).length > 1,
  );
const openings: readonly Opening[] = [
  withChange('edit', 'unconfirmed', 'review'),
  withChange('edit', 'unconfirmed', 'unknown'),
  withChange('remove', 'unconfirmed', 'unknown'),
  withChange('remove', 'refused', 'review'),
  {
    // Before the press the page asks by itself, and after it again.
    steps: [
      ...['send', 'answer', 'answer', 'answer', 'answer'],
      ...['press', 'answer', 'answer', 'answer', 'answer'],
    ],
    stands: (look) => sentAgain(look)?.request?.kind === 'message',
  },
  {
    // An interruption runs after the page has read the conversation for the second request, and the
    // server does not find it under its key any more.
    steps: [
      ...['send', 'answer', 'answer', 'press', 'answer', 'answer'],
      ...['run', 'signInElsewhere', 'answer'],
    ],
    stands: (look) => {
      const { id, request } = sentAgain(look) ?? {};
      const ranBefore = look.commands.some(
        (command) => command.key === id && started(command) && command.signIn !== look.signIn,
      );
      return request?.kind === 'interrupt' && ranBefore;
    },
  },
  {
    // A message without an answer has run, but nobody can tell the page: the conversation went on,
    // and the server does not find the key after a new sign-in.
    steps: [
      ...['send', 'answer', 'answer', 'answer', 'answer', 'runUnheard'],
      ...['press', 'answer', 'answer', 'answer'],
    ],
    stands: ({ input, commands }) =>
      input.messages.some(
        ({ id, delivery }) =>
          delivery.phase === 'unknown' && commands.some((row) => row.key === id && started(row)),
      ),
  },
];

/**
 * Runs every sequence and gives what was before and after each step. One in five begins with an
 * opening, again and again until it stands, and goes on at random like all others.
 */
async function everyStep(
  check: (before: Look, after: Look, story: () => string) => void,
  atTheEnd?: (last: Look, story: () => string) => void,
) {
  for (const seed of seeds) {
    const pick = random(seed);
    const opening = seed % 5 === 0 ? openings[(seed / 5) % openings.length] : undefined;
    let path: string[] = [];
    const story = () => `seed ${String(seed)}: ${path.join(', ')}`;
    const begin = () => {
      vi.setSystemTime(START);
      path = [];
      return world(pick);
    };
    let played = begin();
    const play = async (name?: string) => {
      const before = played.look();
      path.push(await played.step(name));
      check(before, played.look(), story);
    };
    for (let attempt = 0; opening && !opening.stands(played.look()); attempt += 1) {
      if (attempt === 1000) expect.fail(`Nothing leads there: ${opening.steps.join(', ')}`);
      played = begin();
      for (const name of opening.steps) await play(name);
    }
    for (let index = 0; index < 160; index += 1) await play();
    played.readAll();
    atTheEnd?.(played.look(), () => `${story()}, the end`);
  }
}
/** Whether the tab knew the command when it sent the message with this key. */
const knew = ({ knownBefore, rekeyed }: Look, key: string, command: string) => {
  const first = [...rekeyed].find(([, next]) => next === key)?.[0] ?? key;
  return knownBefore.get(first)?.has(command) ?? false;
};
/** Whether the page has to know that the message with this key is not that command. */
const isAnother = (look: Look, key: string, command: string) =>
  knew(look, key, command) || (look.deniedFor.get(key)?.has(command) ?? false);
/**
 * The same as the page sees it. After a new sign-in the server does not know its own message by its
 * key any more. The page cannot tell that, so the text stands there twice until the server has
 * ended that message.
 */
const seemsAnother: typeof isAnother = (look, key, command) =>
  isAnother(look, key, command) ||
  (look.disowned.has(key) && look.commands.some((row) => row.id === command && row.key === key));
/** An answer can still tell which command they are. */
const inDoubt = ({ messages }: Input) =>
  messages.filter(
    ({ request, delivery }) =>
      request && ['sending', 'checking', 'unconfirmed'].includes(delivery.phase),
  );
/**
 * How many of these rows can be messages without an answer at the same time: the text is the same,
 * nothing has said that the message is not the row, and each message is one row at most.
 */
function pairs(
  look: Look,
  rows: readonly { readonly id: string; readonly text: string }[],
  [own, ...rest]: readonly InputMessage[] = inDoubt(look.input),
  isNot = isAnother,
): number {
  if (!own) return 0;
  const taken = rows
    .filter((row) => row.text === own.text && !isNot(look, own.id, row.id))
    .map(
      (row) =>
        1 +
        pairs(
          look,
          rows.filter((other) => other !== row),
          rest,
          isNot,
        ),
    );
  return Math.max(pairs(look, rows, rest, isNot), ...taken);
}
const started = ({ state }: Command) => ['running', 'parked', 'ran', 'lost'].includes(state);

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

/**
 * Decided: two tabs, same words. An interruption cannot be asked about, so the page takes the text
 * that another tab sent for it. A person sees that text in the conversation when the notice goes.
 */
const isTaken = ({ input, commands, taken }: Look, id: string) => {
  const { command, text } = taken.get(id) ?? {};
  const other = commands.find((row) => row.id === command);
  if (!other || other.key.startsWith('key-')) return false;
  return input.conversation.some((row) => row.commandId === other.id && row.text === text);
};

it('loses no message', async () => {
  await everyStep((before, look, story) => {
    const { input, commands, takenBack, hidden, rekeyed, removals } = look;
    for (const message of before.input.messages) {
      const id = rekeyed.get(message.id) ?? message.id;
      if (input.messages.some((row) => row.id === id)) continue;
      if (takenBack.has(message.id) || hidden.has(message.id)) continue;
      if (isTaken(look, message.id)) continue;
      // The key says which command it is. The page can have taken the one of another press for it.
      const own = commands.filter((row) =>
        message.request ? row.key === id : row.id === commandOf(message),
      );
      const quiet = (command: Command) =>
        command.state === 'ran' ||
        (command.state === 'removed' && (removals.has(command.id) || !message.request));
      if (own.some(quiet)) continue;
      if (input.messages.some((row) => own.some((command) => command.id === commandOf(row))))
        continue;
      expect.fail(`${id} is gone. ${story()}`);
    }
  });
});

it('takes only an interruption for a message from elsewhere, and none that it knew before', async () => {
  let taken = 0;
  await everyStep((_before, look, story) => {
    for (const message of look.input.messages) {
      const { id, request } = message;
      const command = commandOf(message);
      const key = look.commands.find((row) => row.id === command)?.key;
      if (!request || !command || key === id) continue;
      taken += 1;
      if (request.kind !== 'interrupt' || knew(look, id, command) || key?.startsWith('key-'))
        expect.fail(`${id} is taken for ${command}. ${story()}`);
    }
  });
  // Otherwise the sequences would not have tried it.
  expect(taken).toBeGreaterThan(0);
});

it('lets a message go only with an end that the server told, or with a press on its row', async () => {
  await everyStep((_before, { vanished }, story) => {
    if (vanished.length) expect.fail(`${vanished.join('; ')}. ${story()}`);
  });
});

it('gives a text that was sent and has no end exactly one place', async () => {
  const seen = new Set<string>();
  let itself = 0;
  let cameBack = 0;
  const views = [{}, { list: true }, { list: true, startsNext: true }];
  await everyStep((_before, look, story) => {
    const { input, commands } = look;
    for (const view of views) {
      const { waiting, others } = onScreen(input, view);
      // The list can name a message before this tab knows its command. Then its row is left away,
      // and no other one is, except for one with the same text of which nothing says that it is not.
      const listed = input.messages.filter(
        ({ request, delivery }) =>
          !request && delivery.phase === 'accepted' && delivery.waiting && !delivery.started,
      );
      const away = listed.filter((row) => !waiting.some(({ id }) => id === row.id));
      const changing = ({ id }: InputMessage) => input.changes.some((row) => row.commandId === id);
      const possible = listed.filter((row) => !changing(row));
      const what = () => JSON.stringify({ away, possible, messages: input.messages });
      if (pairs(look, away) < away.length) expect.fail(`A row is missing: ${what()}. ${story()}`);
      if (pairs(look, possible, inDoubt(input), seemsAnother) > away.length)
        expect.fail(`A message is there twice: ${what()}. ${story()}`);
      // Every list that leaves a row away brings the question that can bring the row back. Nobody
      // can ask about an interruption, so its row stays away until the person decides.
      const askedAbout = inDoubt(input).filter(
        ({ id, request, delivery }) =>
          delivery.phase !== 'unconfirmed' ||
          request?.kind === 'interrupt' ||
          look.asking.includes(id),
      );
      if (look.listed && pairs(look, away, askedAbout) < away.length)
        expect.fail(`Nobody asks about a row: ${what()}. ${story()}`);
      for (const own of inDoubt(input))
        cameBack += Number(
          waiting.some(({ id, text }) => text === own.text && look.deniedFor.get(own.id)?.has(id)),
        );
      for (const { id } of away) {
        const { key } = commands.find((command) => command.id === id)!;
        itself += Number(inDoubt(input).some((own) => own.id === key));
      }
      for (const message of input.messages) {
        const { id, request, delivery } = message;
        if (!request || delivery.phase === 'ended' || delivery.phase === 'refused') continue;
        const rows = waiting.filter((row) => row.id === id);
        const cards = others.filter((row) => row.id === id);
        const shown = input.conversation.some(({ commandId }) => commandId === commandOf(message));
        const started = delivery.phase === 'accepted' && delivery.started === true;
        // The conversation has it. A card can only say something about it.
        const inCards = started ? Number(delivery.notice !== undefined) : 1;
        if (started ? !shown || rows.length > 0 : rows.length + cards.length !== 1)
          expect.fail(`${id} has no place, or two. ${story()}`);
        if (rows.length === 0 && cards.length !== inCards) expect.fail(`${id}. ${story()}`);
        if ([...rows, ...cards].some(({ text }) => text !== textOf(input, message) || !text))
          expect.fail(`${id} has lost its text. ${story()}`);
        seen.add(started ? 'the conversation' : rows.length > 0 ? 'the list' : 'the card');
      }
    }
  });
  expect([...seen].sort()).toEqual(['the card', 'the conversation', 'the list']);
  // Otherwise the sequences would not have tried it.
  expect(itself).toBeGreaterThan(100);
  expect(cameBack).toBeGreaterThan(100);
});

it('gives a text back only if it did not run, or if the message says that nobody knows', async () => {
  let unclear = 0;
  await everyStep((_before, { input, commands, now }, story) => {
    for (const message of input.messages) {
      const { actions } = messageView(input, message, now);
      const action = actions.find(({ type }) => type === 'returned');
      if (!action) continue;
      const { id, delivery, text } = message;
      // The record has it by itself: the conversation does not always name the command.
      if (action.enabled && text !== textOf(input, message)) expect.fail(`${id}. ${story()}`);
      const command = commandOf(message);
      if (!commands.some((row) => (row.key === id || row.id === command) && started(row))) continue;
      if (delivery.phase !== 'unknown') expect.fail(`${id} is ${delivery.phase}. ${story()}`);
      unclear += 1;
    }
  });
  expect(unclear).toBeGreaterThan(0);
});

it('comes to the truth, whatever was lost on the way and in whatever order it is read', async () => {
  const seen = new Set<string>();
  /** A page can hear that a message needs a look before it reads the conversation with its text. */
  const seeReviews = ({ input, commands }: Look, story: () => string) => {
    for (const { id, state, unlisted } of commands) {
      if (state !== 'parked' || input.conversation.some((row) => row.commandId === id)) continue;
      const row = input.messages.find((message) => commandOf(message) === id);
      if (row?.delivery.phase !== 'accepted' || row.delivery.notice !== 'review') continue;
      if (unlisted) seen.add('its status alone says that it needs a look');
      const changes = input.changes.filter(({ commandId }) => commandId === id);
      const isOpenYet = changes.some(isOpen);
      if (onScreen(input).waiting.some((next) => next.id === row.id) !== isOpenYet)
        expect.fail(`${id} has an open edit or removal and no row, or the reverse. ${story()}`);
      if (isOpenYet) seen.add('keeps its row');
      for (const { text, phase } of changes)
        if (text !== undefined && phase === 'unconfirmed') seen.add('an edit to ask about');
        else if (text === undefined && phase === 'refused') seen.add('a failed removal');
    }
  };
  const onTheWay: Parameters<typeof everyStep>[0] = (_before, look, story) => {
    seeReviews(look, story);
    const { input } = look;
    for (const { key, commandId, anew } of input.changes) {
      if (!anew) continue;
      const message = input.messages.find((row) => commandOf(row) === commandId);
      const shown = input.conversation.some((row) => row.commandId === commandId);
      if (message?.delivery.phase !== 'accepted' || shown)
        expect.fail(`${key} comes too late to go out anew. ${story()}`);
      seen.add('can go out anew');
    }
  };
  await everyStep(onTheWay, (last, story) => {
    const { input, commands, known, takenBack, changes, removals, rekeyed, told } = last;
    /** Whether this tab sent the command, knows that, and did not put it away. */
    const missed = ({ id, key }: Command) => {
      const first = [...rekeyed].find(([, next]) => next === key)?.[0] ?? key;
      const open = input.messages.some((row) => row.id === first || row.id === key);
      const settledHere = [first, key].some((name) => takenBack.has(name));
      const has = input.messages.some((row) => row.request && commandOf(row) === id);
      return has || (key.startsWith('key-') && !open && !settledHere && !takenBack.has(id));
    };
    const { waiting, others } = onScreen(input);
    const queue = commands.filter(({ state }) => state === 'waiting');
    // The first one can move from the list into the conversation, and nothing else changes.
    const moved = onScreen(input, { startsNext: true });
    const ids = (rows: readonly InputMessage[]) => rows.map(({ id }) => id);
    expect(ids([...moved.waiting, ...moved.others]).sort(), story()).toEqual(
      ids([...waiting, ...others]).sort(),
    );
    const left = ids(waiting).filter((id) => !ids(moved.waiting).includes(id));
    expect([[], ids(waiting).slice(0, 1)], story()).toContainEqual(left);
    if (left.length > 0) seen.add('runs next');
    // A row of the list stands back while the same text from here has no answer.
    const listed = waiting.map(commandOf);
    const back = queue.filter(({ id }) => !listed.includes(id));
    if (pairs(last, back) < back.length)
      expect.fail(`${back.map(({ id }) => id).join()} is not on the screen. ${story()}`);
    if (back.length > 0) seen.add('stands back');
    expect(
      waiting.map((row) => [commandOf(row), row.text, row.waiting.revision]),
      story(),
    ).toEqual(
      queue
        .filter((command) => !back.includes(command))
        .map(({ id, text, revision }) => [id, text, revision]),
    );
    for (const command of commands) {
      const { id, key: sentAs, text, texts, state } = command;
      const records = input.messages.filter((message) => commandOf(message) === id);
      const notice = others.filter((message) => commandOf(message) === id);
      if (records.length > 1) expect.fail(`${id} is there twice. ${story()}`);
      if (!known.has(id) || state === 'waiting') continue;
      // One that the person dismissed as from elsewhere can turn out to be of this tab.
      const key = told.get(id);
      const own =
        (key !== undefined && !takenBack.has(key)) ||
        records.some((message) => message.request && !takenBack.has(message.id));
      const hasNotice =
        state === 'removed'
          ? missed(command) && !isTaken(last, sentAs)
          : ['lost', 'expired', 'revoked', 'parked'].includes(state) && (own || !takenBack.has(id));
      if (own && takenBack.has(id)) seen.add('dismissed as from elsewhere');
      // This tab can have asked for the removal, and does not always know who was first.
      const unclear = state === 'removed' && removals.has(id);
      if (!unclear && notice.length !== Number(hasNotice))
        expect.fail(`${id} is ${state}. ${story()}`);
      // The conversation shows the last text. Without it, the tab has the last one that it read.
      const shown = input.conversation.some(({ commandId }) => commandId === id);
      for (const message of records) {
        const said = textOf(input, message);
        // The list of reviews has no texts.
        const nameless = !message.request && said === '' && state === 'parked';
        if (!nameless && !(shown ? [text] : texts).includes(said))
          expect.fail(`${id} has another text. ${story()}`);
        // Not every conversation says which command a row is from, so an end keeps the text.
        const kept = message.delivery.phase === 'ended' ? text : '';
        if (shown && message.text !== kept)
          expect.fail(`${id} keeps “${message.text}”. ${story()}`);
      }
      if (hasNotice && !unclear) seen.add(state);
    }
    // An edit or a removal is only open while its message waits.
    for (const { key, commandId, text, phase, anew } of input.changes) {
      if (phase === 'sending') continue;
      const { state, text: last } = commands.find(({ id }) => id === commandId)!;
      if (state !== 'waiting' && (anew || text === undefined || phase === 'unconfirmed'))
        expect.fail(`${key} is ${phase}${anew ? ', to go out anew' : ''}. ${story()}`);
      // Another tab can have changed the text once more, and then this edit is as good as refused.
      if (phase === 'refused' && changes.get(key) === 'applied' && text === last)
        expect.fail(`${key}. ${story()}`);
    }
  });
  expect([...seen].sort()).toEqual([
    'a failed removal',
    'an edit to ask about',
    'can go out anew',
    'dismissed as from elsewhere',
    'expired',
    'its status alone says that it needs a look',
    'keeps its row',
    'lost',
    'parked',
    'removed',
    'revoked',
    'runs next',
    'stands back',
  ]);
});

it('says "Not sent" only about a message that did not run and never will', async () => {
  let refused = 0;
  await everyStep((_before, { input, commands, signIn }, story) => {
    for (const { id, delivery } of input.messages) {
      if (delivery.phase !== 'refused') continue;
      refused += 1;
      // Only one that waited under an earlier sign-in has ended with it, and may be sent once more.
      const isKnown = (command: Command) => started(command) || command.signIn === signIn;
      if (commands.some((command) => command.key === id && isKnown(command)))
        expect.fail(`${id}. ${story()}`);
    }
  });
  expect(refused).toBeGreaterThan(100);
});

it('never ends in a state without a way out', async () => {
  const noticed = new Set<string>();
  await everyStep((_before, { input, waiting, now }, story) => {
    const { canSend, because, retryAt, text } = composer(input, now);
    if (because === 'under-way' && !waiting) expect.fail(story());
    if (because === 'wait' && !(text && retryAt! > now)) expect.fail(story());
    if (!canSend && !because) expect.fail(story());
    for (const message of input.messages) {
      const { status, actions } = messageView(input, message, now);
      const { delivery } = message;
      const notice = delivery.phase === 'accepted' ? delivery.notice : undefined;
      if (notice) noticed.add(notice);
      const settledByServer =
        ['sending', 'checking', 'accepted'].includes(delivery.phase) && !notice;
      const free =
        message.id === input.inBox ||
        actions.some(({ type, enabled }) => type === 'discarded' && enabled);
      if (!status || (!settledByServer && !free)) expect.fail(`${message.id}. ${story()}`);
      if (delivery.phase === 'checking' && !waiting) expect.fail(story());
    }
  });
  expect([...noticed].sort()).toEqual(['review', 'unknown']);
});

it('offers a way to the end of every edit and removal, whatever became of its message', async () => {
  const seen = new Set<string>();
  const views = [{}, { list: true }, { list: true, startsNext: true }];
  await everyStep((_before, { input, waiting, now }, story) => {
    for (const change of input.changes) {
      const { key, commandId, phase, retryAt = 0 } = change;
      if (phase === 'sending') {
        if (!waiting) expect.fail(`${key} waits for no answer. ${story()}`);
        continue;
      }
      // The buttons wait for a time that the server has named, and for nothing else.
      const later = Math.max(now, retryAt);
      const { repeat, discard } = changeActions(input, change, later);
      const press = { type: phase === 'unconfirmed' ? 'change-repeated' : 'change-discarded', key };
      if (!(phase === 'unconfirmed' ? repeat : discard)) expect.fail(`${key}. ${story()}`);
      if (changeInput(input, press as InputEvent, later) === input)
        expect.fail(`${key} does not take the press. ${story()}`);
      if (phase !== 'unconfirmed') continue;
      // Its button stands at the message, and one without an answer stands nowhere else.
      for (const view of views)
        if (!onScreen(input, view).waiting.some((row) => commandOf(row) === commandId))
          expect.fail(`${key} has no message. ${story()}`);
      const message = input.messages.find((row) => commandOf(row) === commandId)!;
      const notice = message.delivery.phase === 'accepted' ? message.delivery.notice : undefined;
      seen.add(`${change.text === undefined ? 'removal' : 'edit'}, ${notice ?? 'waits'}`);
    }
  });
  expect([...seen].sort()).toEqual([
    'edit, review',
    'edit, unknown',
    'edit, waits',
    'removal, unknown',
    'removal, waits',
  ]);
});

it('is changed by a reload only where a request lost its page', async () => {
  const underWay = ['sending', 'checking'];
  await everyStep((_before, { input, saved }, story) => {
    const reloaded = restoredInput(JSON.parse(saved));
    const expected = input.messages.map((message) =>
      underWay.includes(message.delivery.phase)
        ? ({ ...message, delivery: { phase: 'unconfirmed' } } as InputMessage)
        : message,
    );
    expect(reloaded.messages, story()).toMatchObject(
      expected.map(({ delivery: { phase }, ...message }) => ({ ...message, delivery: { phase } })),
    );
    expect(onScreen(reloaded).waiting).toEqual(onScreen({ ...input, messages: expected }).waiting);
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
