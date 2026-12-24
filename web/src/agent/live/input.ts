/**
 * The messages a person sent to one Agent, from the press until each one is settled: the
 * conversation shows it, or the person took it back.
 *
 * Every change is an event below. An event about one message names it and changes no other.
 * No other file keeps input state.
 */
import type { AnswerContext } from '@cma/client';
import { retrySentence } from '../../vocabulary/limits';
import { queuedOutcomeText } from '../transport/queuedCommandOutcomes';

/** What a message needs besides its text to be sent again as the identical request. */
export type MessageRequest =
  | { readonly kind: 'message'; readonly afterTurn?: number }
  | { readonly kind: 'answer'; readonly answer: AnswerContext }
  /** Only a tab of an older version steers. The message it saved still needs an end. */
  | {
      readonly kind: 'interrupt' | 'steer';
      readonly responseId: string;
      readonly turn: number;
      readonly revision: number;
    };

/** Where the tab stood at the press. The key alone does not prove that a message is new. */
export interface SentFrom {
  /** The sign-in, as far as this browser knows it. The server keeps keys per sign-in. */
  readonly signIn: string;
  /** The last event of the conversation that this tab had. */
  readonly after: number;
}

/** Why nobody can find out any more whether a message arrived. */
export type UnknownReason =
  /** The server looks for the key among the messages of the new sign-in only. */
  | 'signed-in-again'
  /** The conversation has a message since then that may be this one. */
  | 'moved-on'
  /** The server has a request with this key and cannot say what became of it. */
  | 'key-taken'
  /** A tab of an older version saved it without its position. */
  | 'not-recorded';

/** How a message can end that the server had and the conversation never shows. */
export type EndedInput = 'expired' | 'unsent' | 'failed' | 'uncertain' | 'access' | 'setup';

export interface AdmittedInput {
  /** The older protocol names its turn instead of a command. */
  readonly commandId: string;
  /** The command that stops the response, if the message interrupts one. */
  readonly controlId?: string;
}

export type Delivery =
  /** The request is on its way. */
  | { readonly phase: 'sending' }
  /** Asking what became of it. An automatic check never sends and holds nothing up. */
  | { readonly phase: 'checking'; readonly automatic?: true; readonly reason?: string }
  /** It may have arrived. A person can ask again. `reason` says what went wrong. */
  | { readonly phase: 'unconfirmed'; readonly reason?: string }
  /** It may have arrived and asking no longer helps. The person decides. */
  | { readonly phase: 'unknown'; readonly because: UnknownReason }
  /** It certainly did not arrive. */
  | { readonly phase: 'refused'; readonly reason?: string }
  /** The server has it. */
  | ({ readonly phase: 'accepted' } & AdmittedInput)
  | { readonly phase: 'ended'; readonly outcome: EndedInput };

export interface InputMessage {
  /** The key of the request. It never changes while the message may have arrived. */
  readonly id: string;
  readonly text: string;
  /** Absent for a message of another tab, of which only the end is shown here. */
  readonly request?: MessageRequest;
  readonly from?: SentFrom;
  readonly delivery: Delivery;
  /** Its text is back in the message box. Sending the box settles this message. */
  readonly inBox?: true;
}

/** A waiting message as the server lists it, from this tab or from anywhere else. */
export interface QueueRow {
  readonly commandId: string;
  readonly responseId: string;
  readonly revision: number;
  readonly text: string;
  /** What the server needs to settle first. Until then the message cannot be changed. */
  readonly notice?: 'checking' | 'unknown' | 'review' | 'uncertain';
}

/** An edit or a removal of a waiting message. It is a request with a key of its own. */
export interface QueueChange {
  readonly key: string;
  readonly commandId: string;
  readonly responseId: string;
  readonly revision: number;
  /** The new text, or nothing for a removal. */
  readonly text?: string;
  /** `unknown`: it may have been applied and the same request cannot tell. */
  readonly phase: 'sending' | 'unconfirmed' | 'unknown' | 'refused';
  readonly reason?: string;
  readonly retryAt?: number;
}

/** A message of a person in the recorded conversation. */
export interface ShownMessage {
  readonly sequence: number;
  readonly text: string;
  readonly commandId?: string;
}

/** `stopping`: the first request of a Stop has not ended yet. What follows it holds nothing. */
export type InputBlock =
  | 'loading'
  | 'checking-access'
  | 'denied'
  | 'read-only'
  | 'sandbox'
  | 'connections'
  | 'funding'
  | 'stopping';

export interface Input {
  readonly blocked?: InputBlock;
  /** The time the server named. No message is sent before it, whatever its kind. */
  readonly retryAt?: number;
  readonly messages: readonly InputMessage[];
  readonly changes: readonly QueueChange[];
  readonly queue: readonly QueueRow[];
  readonly conversation: readonly ShownMessage[];
  /** Commands of this tab that have ended here. A list that was read earlier still has them. */
  readonly settled: readonly string[];
}

export const noInput: Input = {
  messages: [],
  changes: [],
  queue: [],
  conversation: [],
  settled: [],
};

/** How a request or a check ended. `retryAt` is the time the server named. */
export type MessageResult =
  | ({ readonly state: 'accepted' } & AdmittedInput)
  | { readonly state: 'unconfirmed'; readonly reason?: string; readonly retryAt?: number }
  | { readonly state: 'unknown'; readonly because: UnknownReason }
  | { readonly state: 'refused'; readonly reason?: string; readonly retryAt?: number };

export type ChangeResult =
  | { readonly state: 'applied'; readonly revision?: number }
  | { readonly state: 'unconfirmed'; readonly reason?: string; readonly retryAt?: number }
  | { readonly state: 'unknown' | 'refused'; readonly reason?: string };

type MessageEvent =
  /** Find out what became of it, for a person or because the page opened. */
  | { readonly type: 'asked'; readonly id: string; readonly automatic?: true }
  /** The server does not know it, `repeatable` agreed, and the same request goes out again. */
  | { readonly type: 'repeated'; readonly id: string }
  /** Nothing was admitted under this key, and the same press goes on as another request. */
  | {
      readonly type: 'rekeyed';
      readonly id: string;
      readonly to: string;
      readonly request: MessageRequest;
    }
  | { readonly type: 'answered'; readonly id: string; readonly result: MessageResult }
  /** The text went back into the empty message box. */
  | { readonly type: 'returned'; readonly id: string }
  | { readonly type: 'discarded'; readonly id: string };

type ChangeEvent =
  | {
      readonly type: 'changed';
      readonly key: string;
      readonly commandId: string;
      readonly text?: string;
    }
  | { readonly type: 'change-repeated'; readonly key: string }
  | { readonly type: 'change-answered'; readonly key: string; readonly result: ChangeResult }
  | { readonly type: 'change-discarded'; readonly key: string };

export type InputEvent =
  /** Access, ownership and the Sandbox decide this, independent of any message. */
  | { readonly type: 'availability'; readonly blocked?: InputBlock }
  /** Everything that people have in the recorded conversation now. */
  | { readonly type: 'conversation'; readonly messages: readonly ShownMessage[] }
  /** Everything that waits on the server now. */
  | { readonly type: 'queue'; readonly rows: readonly QueueRow[] }
  | {
      readonly type: 'ended';
      readonly commandId: string;
      readonly text: string;
      readonly outcome: EndedInput | 'removed';
    }
  | {
      readonly type: 'pressed';
      readonly id: string;
      readonly text: string;
      readonly request: MessageRequest;
      readonly from: SentFrom;
      /** A suggested answer does not use the message box. */
      readonly box: boolean;
    }
  /** The person emptied the message box without sending it. */
  | { readonly type: 'emptied' }
  | MessageEvent
  | ChangeEvent;

const onItsWay = ({ phase }: Delivery) => phase === 'sending' || phase === 'checking';
const uncertain = ({ phase }: Delivery) => phase === 'unconfirmed' || phase === 'unknown';
/** One request at a time. An automatic check only reads, so it holds nobody up. */
const underWay = ({ delivery }: InputMessage) =>
  delivery.phase === 'sending' || (delivery.phase === 'checking' && !delivery.automatic);
const commandOf = ({ delivery }: InputMessage) =>
  delivery.phase === 'accepted' ? delivery.commandId : undefined;
const isShown = (input: Input, command: string) =>
  input.conversation.some(({ commandId }) => commandId === command);
/** The record stays small: only a very recent command can still be in an earlier list. */
const settle = (settled: readonly string[], command: string | undefined) =>
  command === undefined || settled.includes(command) ? settled : [...settled, command].slice(-200);

/** Both lists are reported whole and often. The same list again is no change. */
function sameRows<T extends QueueRow | ShownMessage>(left: readonly T[], right: readonly T[]) {
  return (
    left.length === right.length &&
    left.every(
      (row, index) => row === right[index] || JSON.stringify(row) === JSON.stringify(right[index]),
    )
  );
}

export function changeInput(input: Input, event: InputEvent, now: number): Input {
  switch (event.type) {
    case 'availability':
      return input.blocked === event.blocked ? input : { ...input, blocked: event.blocked };
    case 'conversation':
      return sameRows(input.conversation, event.messages)
        ? input
        : afterConversation({ ...input, conversation: event.messages });
    case 'queue': {
      const queue = currentRows(input, event.rows);
      return sameRows(input.queue, queue) ? input : { ...input, queue };
    }
    case 'ended':
      return afterEnd(input, event);
    case 'pressed': {
      const { id, text, request, from, box } = event;
      if (!composer(input, now).canSend || input.messages.some((row) => row.id === id))
        return input;
      const kept = input.messages.filter(({ inBox }) => !(box && inBox));
      const message: InputMessage = { id, text, request, from, delivery: { phase: 'sending' } };
      return { ...input, retryAt: undefined, messages: [...kept, message] };
    }
    case 'emptied':
      return input.messages.some(({ inBox }) => inBox)
        ? { ...input, messages: input.messages.map((row) => ({ ...row, inBox: undefined })) }
        : input;
    case 'changed':
    case 'change-repeated':
    case 'change-answered':
    case 'change-discarded':
      return afterChange(input, event, now);
    default:
      return afterMessage(input, event, now);
  }
}

function afterMessage(input: Input, event: MessageEvent, now: number): Input {
  const message = input.messages.find(({ id }) => id === event.id);
  if (!message) return input;
  const { delivery } = message;
  const others = input.messages.filter((row) => row !== message);
  const replace = (next: Partial<InputMessage>): Input => ({
    ...input,
    messages: input.messages.map((row) => (row === message ? { ...message, ...next } : row)),
  });
  switch (event.type) {
    case 'asked':
      if (delivery.phase !== 'unconfirmed') return input;
      if (event.automatic)
        return replace({ delivery: { ...delivery, phase: 'checking', automatic: true } });
      return composer(input, now).canSend ? replace({ delivery: { phase: 'checking' } }) : input;
    case 'repeated':
      return delivery.phase === 'checking' && !delivery.automatic
        ? replace({ delivery: { phase: 'sending' } })
        : input;
    case 'rekeyed':
      return delivery.phase === 'sending' && !others.some(({ id }) => id === event.to)
        ? replace({ id: event.to, request: event.request })
        : input;
    case 'answered':
      return afterAnswer(input, message, event.result, replace);
    case 'returned':
      return canReturn(input, message) ? replace({ inBox: true }) : input;
    case 'discarded':
      return onItsWay(delivery) || delivery.phase === 'accepted'
        ? input
        : { ...input, messages: others };
  }
}

/** While it may have arrived and the server can still tell, its text cannot go out anew. */
function canReturn(input: Input, { text, delivery: { phase } }: InputMessage) {
  return (
    (phase === 'refused' || phase === 'unknown' || phase === 'ended') &&
    text.trim() !== '' &&
    !input.messages.some(({ inBox }) => inBox)
  );
}

function afterAnswer(
  input: Input,
  message: InputMessage,
  result: MessageResult,
  replace: (next: Partial<InputMessage>) => Input,
): Input {
  const { phase } = message.delivery;
  if (result.state === 'accepted') {
    if (phase === 'accepted' || phase === 'ended') return input;
    const { commandId, controlId } = result;
    // It was removed from the queue, or it ended, before this answer came.
    if (input.settled.includes(commandId))
      return { ...input, messages: input.messages.filter((row) => row !== message) };
    return settleShown(
      replace({ delivery: { phase: 'accepted', commandId, controlId }, inBox: undefined }),
      message.id,
    );
  }
  // An answer that comes late cannot take back what is known.
  if (!onItsWay(message.delivery)) return input;
  if (result.state === 'unknown')
    return settleShown(
      replace({ delivery: { phase: 'unknown', because: result.because } }),
      message.id,
    );
  const { state, retryAt } = result;
  // An automatic check that finds nothing out leaves the reason that was there before.
  const known = message.delivery.phase === 'checking' ? message.delivery.reason : undefined;
  const reason = result.reason ?? known;
  const next = settleShown(replace({ delivery: { phase: state, reason } }), message.id);
  return retryAt === undefined ? next : { ...next, retryAt: Math.max(retryAt, input.retryAt ?? 0) };
}

/** The recorded message that this one became, if the conversation shows it already. */
function shownAs(input: Input, { text, request, from, delivery }: InputMessage) {
  if (delivery.phase === 'accepted')
    return input.conversation.find(({ commandId }) => commandId === delivery.commandId);
  // Two people or two tabs can send the same text, so only a command proves which message it is.
  // An interruption is the one exception, because the server has no way to look it up without
  // sending it again. It runs right after the response that it stopped, so it is the very next
  // message or it is not there. The same text from elsewhere in that place is taken for it.
  if (!uncertain(delivery) || request?.kind !== 'interrupt' || !from) return;
  const next = input.conversation.find(({ sequence }) => sequence > from.after);
  return next?.text === text && !attributed(input, next.commandId) ? next : undefined;
}

/**
 * Unconfirmed messages whose text just came into the conversation. Asking the server about them
 * gives the command, which settles the right one.
 */
export function perhapsShown(before: Input, after: Input): readonly string[] {
  if (before.conversation === after.conversation) return [];
  const known = new Set(before.conversation.map(({ sequence }) => sequence));
  const added = after.conversation.filter(
    (row) => !known.has(row.sequence) && !attributed(after, row.commandId),
  );
  return after.messages
    .filter(({ delivery, text }) => {
      return delivery.phase === 'unconfirmed' && added.some((row) => row.text === text);
    })
    .map(({ id }) => id);
}

/** Whether this tab knows which of its own messages the command is. */
function attributed(input: Input, commandId: string | undefined) {
  return (
    commandId !== undefined &&
    (input.settled.includes(commandId) ||
      input.messages.some((message) => commandOf(message) === commandId))
  );
}

function settleShown(input: Input, id: string): Input {
  const message = input.messages.find((row) => row.id === id);
  const shown = message && shownAs(input, message);
  return shown
    ? {
        ...input,
        messages: input.messages.filter((row) => row !== message),
        settled: settle(input.settled, shown.commandId),
      }
    : input;
}

function afterConversation(input: Input): Input {
  const settled = input.messages.reduce((next, { id }) => settleShown(next, id), input);
  const changes = settled.changes.flatMap((change) => {
    const shown = settled.conversation.find(({ commandId }) => commandId === change.commandId);
    return shown ? startedDuringChange(change, shown.text) : [change];
  });
  return {
    ...settled,
    changes,
    queue: settled.queue.filter(({ commandId }) => !isShown(settled, commandId)),
  };
}

/** An edit that did not make it keeps its text. A removal that came too late has no use. */
function startedDuringChange(change: QueueChange, text: string): QueueChange[] {
  if (change.phase === 'sending') return [change];
  if (change.text === undefined || change.text === text) return [];
  return [{ ...change, phase: 'refused', retryAt: undefined }];
}

/** A list that was read before an edit was confirmed must not bring the old text back. */
function currentRows(input: Input, rows: readonly QueueRow[]): readonly QueueRow[] {
  return rows.flatMap((row) => {
    if (input.settled.includes(row.commandId) || isShown(input, row.commandId)) return [];
    const known = input.queue.find(({ commandId }) => commandId === row.commandId);
    return [known && known.revision > row.revision ? known : row];
  });
}

function afterEnd(
  input: Input,
  { commandId, text, outcome }: Extract<InputEvent, { type: 'ended' }>,
): Input {
  if (input.settled.includes(commandId) || isShown(input, commandId)) return input;
  const own = input.messages.find((message) => commandOf(message) === commandId);
  const rest = {
    ...input,
    settled: settle(input.settled, commandId),
    queue: input.queue.filter((row) => row.commandId !== commandId),
    changes: input.changes.flatMap((change) =>
      change.commandId === commandId ? startedDuringChange(change, text) : [change],
    ),
  };
  if (outcome === 'removed')
    return { ...rest, messages: input.messages.filter((message) => message !== own) };
  const delivery = { phase: 'ended', outcome } as const;
  return {
    ...rest,
    messages: own
      ? input.messages.map((message) => (message === own ? { ...own, delivery } : message))
      : [...input.messages, { id: commandId, text, delivery }],
  };
}

function afterChange(input: Input, event: ChangeEvent, now: number): Input {
  if (event.type === 'changed') {
    const { key, commandId, text } = event;
    const row = input.queue.find((waiting) => waiting.commandId === commandId);
    if (!row || row.notice || input.changes.some((change) => change.commandId === commandId))
      return input;
    const { responseId, revision } = row;
    const change = { key, commandId, responseId, revision, text, phase: 'sending' } as const;
    return { ...input, changes: [...input.changes, change] };
  }
  const change = input.changes.find(({ key }) => key === event.key);
  if (!change) return input;
  const replace = (...next: QueueChange[]): Input => ({
    ...input,
    changes: input.changes.flatMap((row) => (row === change ? next : [row])),
  });
  switch (event.type) {
    case 'change-repeated':
      return change.phase === 'unconfirmed' && now >= (change.retryAt ?? now)
        ? replace({ ...change, phase: 'sending', reason: undefined, retryAt: undefined })
        : input;
    case 'change-discarded':
      return change.phase === 'sending' ? input : replace();
    case 'change-answered': {
      if (change.phase !== 'sending') return input;
      const { result } = event;
      if (result.state === 'applied') return applied(replace(), change, result.revision);
      const retryAt = result.state === 'unconfirmed' ? result.retryAt : undefined;
      const next = { ...change, phase: result.state, reason: result.reason, retryAt };
      const shown = input.conversation.find(({ commandId }) => commandId === change.commandId);
      return replace(...(shown ? startedDuringChange(next, shown.text) : [next]));
    }
  }
}

function applied(
  input: Input,
  { commandId, revision, text }: QueueChange,
  next = revision + 1,
): Input {
  if (text === undefined)
    return {
      ...input,
      settled: settle(input.settled, commandId),
      queue: input.queue.filter((row) => row.commandId !== commandId),
      messages: input.messages.filter((message) => commandOf(message) !== commandId),
    };
  return {
    ...input,
    queue: input.queue.map((row) =>
      row.commandId === commandId && row.revision < next ? { ...row, text, revision: next } : row,
    ),
    messages: input.messages.map((message) =>
      commandOf(message) === commandId ? { ...message, text } : message,
    ),
  };
}

/**
 * Whether the identical request may go out again after the server said it does not know the
 * key. Within one sign-in the server admits a key once. After a new sign-in it looks among
 * other keys, so the conversation has to rule out that the first copy ran. The order is:
 * ask the server, read the conversation, call this, send.
 */
export function repeatable(
  { messages, conversation, queue, settled }: Input,
  id: string,
  signIn: string,
): true | UnknownReason {
  const message = messages.find((row) => row.id === id);
  if (!message?.from) return 'not-recorded';
  if (message.from.signIn !== signIn) return 'signed-in-again';
  const known = { ...noInput, messages, settled };
  const { after } = message.from;
  return conversation.some((row) => row.sequence > after && !attributed(known, row.commandId)) ||
    queue.some((row) => row.text === message.text && !attributed(known, row.commandId))
    ? 'moved-on'
    : true;
}

/** What a reload keeps. The rest is read from the server again. */
export type SavedInput = Pick<Input, 'retryAt' | 'messages' | 'changes' | 'settled'>;

/** To be written after every change, because a page can go away at any moment. */
export function savedInput({ retryAt, messages, changes, settled }: Input): SavedInput {
  return { retryAt, messages, changes, settled };
}

/** A new page. It never gets the answers to the requests of the page before it. */
export function restoredInput(saved: SavedInput): Input {
  return {
    ...noInput,
    ...saved,
    messages: saved.messages.map((message) =>
      onItsWay(message.delivery) ? { ...message, delivery: { phase: 'unconfirmed' } } : message,
    ),
    changes: saved.changes.map((change) =>
      change.phase === 'sending' ? { ...change, phase: 'unconfirmed' } : change,
    ),
  };
}

export interface Composer {
  readonly canSend: boolean;
  readonly because?: 'blocked' | 'under-way' | 'wait';
  /** The one time that the text names and that the button waits for. */
  readonly retryAt?: number;
  readonly text?: string;
}

/** Whether another message can be sent. One without a known answer never prevents it. */
export function composer({ blocked, messages, retryAt }: Input, now: number): Composer {
  if (blocked) return { canSend: false, because: 'blocked' };
  if (messages.some(underWay)) return { canSend: false, because: 'under-way' };
  return retryAt === undefined || now >= retryAt
    ? { canSend: true }
    : { canSend: false, because: 'wait', retryAt, text: retrySentence(retryAt) };
}

export interface MessageView {
  /** The word under the message. */
  readonly status: string;
  /** Stands at the message, so that nobody can take it for another one. */
  readonly text?: string;
  readonly actions: readonly {
    readonly type: 'asked' | 'returned' | 'discarded';
    readonly label: string;
    readonly enabled: boolean;
  }[];
}

const unknownReasons: Record<UnknownReason, string> = {
  'signed-in-again': 'You signed in again after sending it.',
  'moved-on': 'The conversation has other messages since then.',
  'key-taken': 'The server may already have received it.',
  'not-recorded': 'It was sent from an earlier version of this page.',
};

/** The message can still run, so this must not look like taking it back. */
const dismissal = '“Dismiss” hides it here and does not take it back.';

/** Everything a screen says and offers about one message. */
export function messageView(input: Input, message: InputMessage, now: number): MessageView {
  const { delivery } = message;
  const discard = { type: 'discarded', label: 'Dismiss', enabled: true } as const;
  // A text that is back in the message box can be sent, changed or deleted there.
  const decide: MessageView['actions'] = message.inBox
    ? []
    : [
        { type: 'returned', label: 'Restore to draft', enabled: canReturn(input, message) },
        discard,
      ];
  switch (delivery.phase) {
    case 'sending':
      return { status: 'Sending…', actions: [] };
    case 'checking':
      return { status: 'Checking your message receipt', text: delivery.reason, actions: [] };
    case 'accepted': {
      const waiting = input.queue.some(({ commandId }) => commandId === delivery.commandId);
      return { status: waiting ? 'Queued' : 'Sent', actions: [] };
    }
    case 'unconfirmed': {
      const ask = {
        type: 'asked',
        label: 'Try again',
        enabled: composer(input, now).canSend,
      } as const;
      return {
        status: 'Awaiting confirmation',
        text: `${delivery.reason ?? 'We can’t confirm this message arrived.'} ${dismissal}`,
        actions: [ask, discard],
      };
    }
    case 'unknown':
      return {
        status: 'Not confirmed',
        text: [
          `We can’t find out whether this message arrived. ${unknownReasons[delivery.because]} Check the conversation before you send it again.`,
          ...(message.inBox ? [] : [dismissal]),
        ].join(' '),
        actions: decide,
      };
    case 'refused':
      return {
        status: 'Not sent',
        text: delivery.reason,
        actions: decide,
      };
    case 'ended':
      return { status: queuedOutcomeText[delivery.outcome], actions: decide };
    default:
      return delivery satisfies never;
  }
}
