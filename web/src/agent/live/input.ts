/**
 * The messages to one Agent, from the press until nothing can happen to them any more. A
 * message has one record. What became of it follows from that record and its command, never
 * from a row that is missing in a list, and never from the order in which facts arrive.
 *
 * Every change is an event below. An event about one message names it and changes no other.
 * No other file keeps input state.
 */
import type { AnswerContext } from '@cma/client';
import { retrySentence } from '../../vocabulary/limits';
import { queuedOutcomeText } from '../transport/queuedCommandOutcomes';

/** A message that asks for nothing else. The server can look for it by its key. */
export type OrdinaryRequest =
  /** `afterTurn`: the server takes it only if this is still the last turn. */
  | { readonly kind: 'message'; readonly afterTurn?: number }
  /** `written`: the person changed the suggested text in the message box. */
  | { readonly kind: 'answer'; readonly answer: AnswerContext; readonly written?: true };

/** A message that stops a response, as long as the Agent is still at this revision. */
export interface InterruptRequest {
  readonly kind: 'interrupt';
  readonly responseId: string;
  readonly turn: number;
  readonly revision: number;
}

/** What a message needs besides its text to be sent again as the identical request. */
export type MessageRequest =
  | OrdinaryRequest
  | InterruptRequest
  /** Only a tab of an older version steers. The message it saved still needs an end. */
  | (Omit<InterruptRequest, 'kind'> & { readonly kind: 'steer' });

/** Where the tab stood at the press. The key alone does not prove that a message is new. */
export interface SentFrom {
  /** The sign-in, as far as this browser knows it. The server keeps keys per sign-in. */
  readonly signIn: string;
  /** The last event of the conversation that this tab had. */
  readonly after: number;
  /** Until then the server knows the key after a new sign-in too. Not every route does that. */
  readonly keptUntil?: number;
}

/** Why nobody can find out any more whether a message arrived. */
export type UnknownReason =
  /** The server looks for the key among the messages of the new sign-in only. */
  | 'signed-in-again'
  /** The conversation has a message since then that may be this one. */
  | 'moved-on'
  /** The server has a request with this key and cannot say what became of it. */
  | 'key-taken'
  /** An older version saved it or was open since then, or the browser refused to keep its copy. */
  | 'not-recorded';

/** How a message can end that the server had and the conversation never shows. */
export type EndedInput =
  | 'expired'
  | 'unsent'
  | 'failed'
  | 'uncertain'
  | 'access'
  | 'setup'
  /** Somebody took it out of the queue. If this tab did, nothing is left to say about it. */
  | 'cancelled';

export interface AdmittedInput {
  /** The older protocol names its turn instead of a command. */
  readonly commandId: string;
  /** The command that stops the response, if the message interrupts one. */
  readonly controlId?: string;
}

/** What the server lists about a message that waits. */
export interface Waiting {
  readonly responseId: string;
  readonly revision: number;
  /** Its position in the list. */
  readonly place: number;
  /** The server lets nobody change or remove it any more. */
  readonly locked?: true;
}

/** Why a message that has not ended needs the attention of the person. */
export type Notice =
  /** The server handed it to the Agent and stopped there, until somebody has looked at it. */
  | 'review'
  /** The runtime went away while it worked on the message. The server still looks into it. */
  | 'uncertain'
  /** Its status could not be read. */
  | 'unknown';

/** The server has it. The record stays until the server has said how it ended. */
export interface Accepted extends AdmittedInput {
  readonly phase: 'accepted';
  /** Never together with `notice`: the server lists only what it has not handed to the Agent. */
  readonly waiting?: Waiting;
  readonly notice?: Notice;
  /** The last question about its status had no answer. What is known of it stays. */
  readonly unread?: true;
  /** A list was read that does not have it, so it waits no longer. */
  readonly left?: true;
  /** The conversation shows it, so that it no longer stands among the messages here. */
  readonly started?: true;
}

export interface Ended {
  readonly phase: 'ended';
  readonly commandId: string;
  readonly outcome: EndedInput;
}

export type Delivery =
  /** The request is on its way. */
  | { readonly phase: 'sending' }
  /**
   * Asking what became of it. `automatic`: right after a request without an answer. That never
   * sends and holds nothing up. A later question of the page is not shown at all.
   */
  | { readonly phase: 'checking'; readonly automatic?: true; readonly reason?: string }
  /** It may have arrived. A person can ask again. `reason` says what went wrong. */
  | { readonly phase: 'unconfirmed'; readonly reason?: string }
  /** It may have arrived and asking no longer helps. The person decides. */
  | { readonly phase: 'unknown'; readonly because: UnknownReason }
  /** It certainly did not arrive. `closed`: the server takes no other answer in its place. */
  | { readonly phase: 'refused'; readonly reason?: string; readonly closed?: true }
  | Accepted
  | Ended;

/** A message that this tab sent. */
export interface OwnMessage {
  /** The key of the request. It never changes while the message may have arrived. */
  readonly id: string;
  /**
   * What the server has, as far as this tab knows. An edit changes it. It is empty while the
   * conversation shows the message and the message has no end: see `textOf`.
   */
  readonly text: string;
  readonly request: MessageRequest;
  readonly from?: SentFrom;
  /**
   * As long as it has no answer: the messages from elsewhere that it is not, by their command. They
   * had not started, and the tab knew them at the press, or before the server did not know the key.
   */
  readonly others?: readonly string[];
  /**
   * The person put away another message with this text that had no answer. The conversation can show
   * that one, so nothing in it is taken for this message any more.
   */
  readonly doubled?: true;
  readonly delivery: Delivery;
}

export type OrdinaryMessage = OwnMessage & { readonly request: OrdinaryRequest };

/** A message from another tab or device. This tab knows it from the server's lists only. */
export interface OtherMessage {
  /** Its command. */
  readonly id: string;
  /** Empty if only the list of reviews named it, because that list has no texts. */
  readonly text: string;
  readonly request?: undefined;
  readonly delivery: Accepted | Ended;
}

export type InputMessage = OwnMessage | OtherMessage;

/** A row of the server's list of messages that wait. */
export interface QueueRow extends Omit<Waiting, 'place'> {
  readonly commandId: string;
  readonly text: string;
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
  /** The refusal of this edit was not about the message, so the same text can go out anew. */
  readonly anew?: true;
}

/** A message of a person in the recorded conversation. */
export interface ShownMessage {
  readonly sequence: number;
  readonly text: string;
  readonly commandId?: string;
}

/** `stopping`: the first request of a Stop has not ended yet. What follows it holds nothing. */
export type InputBlock =
  'loading' | 'checking-access' | 'denied' | 'read-only' | 'sandbox' | 'stopping';

/** A message that is gone from here. A list that was read earlier can still have its command. */
export interface Settled {
  /** Only a message that the person put away without an answer has none. It has `text` instead. */
  readonly commandId?: string;
  /** How that message begins. The conversation can still show it, and nobody can say so then. */
  readonly text?: string;
  /** Whether this tab sent the message. */
  readonly own: boolean;
  /**
   * The person put it away here. That says nothing about what became of it. `until-listed`: nobody
   * could say whether it still waits, so a list of the server shows it again.
   */
  readonly hidden?: 'for-good' | 'until-listed';
  /** Somebody took it out of the queue. An answer can still say that this tab had sent it. */
  readonly cancelled?: true;
}

export interface Input {
  readonly blocked?: InputBlock;
  /** The time the server named. No message is sent before it, whatever its kind. */
  readonly retryAt?: number;
  /** A later one for the questions about messages only. A new page has to ask to learn it. */
  readonly statusRetryAt?: number;
  readonly messages: readonly InputMessage[];
  /** The message whose text is back in the message box. Sending the box settles it. */
  readonly inBox?: string;
  readonly changes: readonly QueueChange[];
  readonly conversation: readonly ShownMessage[];
  readonly settled: readonly Settled[];
}

export const noInput: Input = {
  messages: [],
  changes: [],
  conversation: [],
  settled: [],
};

/** How a request or a check ended. `retryAt` is the time the server named. */
export type MessageResult =
  /** A route that names no command leaves nothing to follow, so the message ends here. */
  | ({ readonly state: 'accepted' } & (AdmittedInput | { readonly commandId?: undefined }))
  | {
      readonly state: 'unconfirmed';
      readonly reason?: string;
      readonly retryAt?: number;
      /** The server does not know the key. These were known here when it was asked. */
      readonly others?: readonly string[];
    }
  | {
      readonly state: 'unknown';
      readonly because: UnknownReason;
      readonly retryAt?: number;
    }
  | {
      readonly state: 'refused';
      readonly reason?: string;
      readonly retryAt?: number;
      readonly closed?: true;
    };

export type ChangeResult =
  | { readonly state: 'applied'; readonly revision?: number }
  | { readonly state: 'unconfirmed'; readonly reason?: string; readonly retryAt?: number }
  | {
      readonly state: 'refused';
      readonly reason?: string;
      readonly retryAt?: number;
      readonly anew?: true;
    }
  | { readonly state: 'unknown' }
  /** It never left the page, and its text still stands where it was written. */
  | { readonly state: 'withdrawn' };

type MessageEvent =
  /** Find out what became of it, for a person or right after a request without an answer. */
  | { readonly type: 'asked'; readonly id: string; readonly automatic?: true }
  /** The server does not know it, `repeatable` agreed, and the same request goes out again. */
  | { readonly type: 'repeated'; readonly id: string }
  /** Nothing was admitted under this key. The press goes on as another request under `nextKey`. */
  | { readonly type: 'rekeyed'; readonly id: string; readonly request: MessageRequest }
  | {
      readonly type: 'answered';
      readonly id: string;
      readonly result: MessageResult;
      /** Nobody has pressed for it. A person can have asked again meanwhile. */
      readonly byItself?: true;
    }
  /** The text went back into the empty message box. */
  | { readonly type: 'returned'; readonly id: string }
  | { readonly type: 'discarded'; readonly id: string };

type ChangeEvent =
  | {
      readonly type: 'changed';
      readonly key: string;
      readonly commandId: string;
      readonly text?: string;
      /** The one that the person saw, if the list can have a later one by now. */
      readonly revision?: number;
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
  /**
   * What the server says about a message that has not ended. `askForEnd` reports it, and so does
   * the server's list of reviews. Without a notice there is nothing special about it.
   */
  | { readonly type: 'observed'; readonly commandId: string; readonly notice?: Notice }
  /** The server named a time in the answer to such a question. Of several the latest counts. */
  | { readonly type: 'status-held'; readonly until: number }
  /**
   * The server's last word on an accepted message. On the older protocol nobody can ask for it.
   * There a message ends as `ran` when the conversation shows it.
   */
  | {
      readonly type: 'ended';
      readonly commandId: string;
      /** `missing`: the server does not know the command, although this person can read the Agent. */
      readonly outcome: EndedInput | 'ran' | 'missing';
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
/** The person decides what to do with the text, because nothing else can happen to it. */
const leftToThePerson = ({ phase }: Delivery) =>
  phase === 'refused' || phase === 'unknown' || phase === 'ended';
/** The server says that the Agent never got it. After any other end it may have done something. */
const neverHandedOver: ReadonlySet<EndedInput> = new Set(['expired', 'unsent', 'cancelled']);
const mayGoOutAnew = (delivery: Delivery) =>
  leftToThePerson(delivery) &&
  (delivery.phase !== 'ended' || neverHandedOver.has(delivery.outcome));
/** An edit or a removal without an answer that says how it ended. */
export const isOpen = ({ phase }: QueueChange) => phase === 'sending' || phase === 'unconfirmed';
/** One request at a time. An automatic question only reads, so it holds nobody up. */
const underWay = ({ delivery }: InputMessage) =>
  delivery.phase === 'sending' || (delivery.phase === 'checking' && !delivery.automatic);
/** The server names these two only for a message that the Agent already has. */
const handedOver = ({ notice }: Accepted) => notice === 'review' || notice === 'uncertain';
const isOwn = (message: InputMessage): message is OwnMessage => message.request !== undefined;
const isInterruption = ({ request }: OwnMessage) => request.kind === 'interrupt';
/** No answer says yet what became of it. */
const isOpenMessage = ({ delivery }: OwnMessage) => onItsWay(delivery) || uncertain(delivery);
export const commandOf = ({ delivery }: InputMessage) =>
  delivery.phase === 'accepted' || delivery.phase === 'ended' ? delivery.commandId : undefined;
/**
 * What the tab knows from elsewhere and the conversation does not show yet. One of its own that the
 * person put away is among them if a list can still name it, because it comes back like the others.
 */
export const waitingElsewhere = (input: Input) =>
  [
    ...input.messages.filter((message) => !isOwn(message)).map(commandOf),
    ...input.settled
      .filter(({ own, hidden }) => !own || hidden === 'until-listed')
      .map(({ commandId }) => commandId),
  ].filter((command) => command !== undefined && !shownWith(input, command)) as string[];
const withCommand = ({ messages }: Input, command: string) =>
  messages.find((message) => commandOf(message) === command);
const shownWith = ({ conversation }: Input, command: string) =>
  conversation.find(({ commandId }) => commandId === command);
/**
 * What a message says. From its start on, the conversation has the text and the record has none. A
 * message that ended has it again, because not every conversation says which command a row is from.
 */
export const textOf = (input: Input, message: InputMessage) => {
  const commandId = commandOf(message);
  const shown = commandId === undefined ? undefined : shownWith(input, commandId);
  return shown?.text ?? message.text;
};
/** Whether a list that names the command says nothing new. */
const isSettled = ({ settled }: Input, command: string) =>
  settled.some(({ commandId, hidden }) => commandId === command && hidden !== 'until-listed');

const same = (left: object | undefined, right: object | undefined) =>
  left === right || JSON.stringify(left) === JSON.stringify(right);
/** Both lists are reported whole and often. The same list again is no change. */
const sameRows = (left: readonly object[], right: readonly object[]) =>
  left.length === right.length && left.every((row, index) => same(row, right[index]));

const replaced = (input: Input, message: InputMessage, next: InputMessage): Input => ({
  ...input,
  messages: input.messages.map((row) => (row === message ? next : row)),
});

/** The record stays small. Only a very recent command can still be in an earlier list. */
const remembered = (rows: readonly Settled[], last: Settled) =>
  [
    ...rows.filter(({ commandId, text }) => commandId !== last.commandId || text !== last.text),
    last,
  ].slice(-200);
/** The same beginning is enough to leave the decision to the person, and it keeps texts short. */
const beginning = (text: string) => text.slice(0, 200);

function without(
  input: Input,
  message: InputMessage,
  { commandId = commandOf(message), hidden, cancelled }: Partial<Settled> = {},
): Input {
  const messages = input.messages.filter((row) => row !== message);
  if (commandId === undefined) return { ...input, messages };
  // The list can have named it again after it was put away. It is still from this tab then.
  const own = isOwn(message) || attributed(input, commandId);
  const settled = remembered(input.settled, { commandId, own, hidden, cancelled });
  return { ...input, messages, settled };
}

/**
 * The person no longer wants to see it. That proves nothing about where its text went, so an equal
 * interruption does not take that text because of it, whether it is here already or comes later.
 */
function putAway(input: Input, message: InputMessage): Input {
  const next = without(input, message, { hidden: 'for-good' });
  if (!isOwn(message) || !uncertain(message.delivery)) return next;
  const messages = next.messages.map((row) =>
    isOwn(row) && isOpenMessage(row) && isInterruption(row) && row.text === message.text
      ? { ...row, doubled: true as const }
      : row,
  );
  const text = beginning(message.text);
  return {
    ...next,
    messages,
    settled: remembered(next.settled, { own: true, hidden: 'for-good', text }),
  };
}

const wasPutAway = ({ settled }: Input, text: string) =>
  settled.some((row) => row.text === beginning(text));

/**
 * The key of a press that goes on as another request. It follows from the first one, so a page
 * that was closed before it could save the new key comes to the same key again.
 */
export const nextKey = (id: string) => `${id}-next`;

export function changeInput(input: Input, event: InputEvent, now: number): Input {
  const next = afterEvent(input, event, now);
  return next === input ? input : consistent(next);
}

function afterEvent(input: Input, event: InputEvent, now: number): Input {
  switch (event.type) {
    case 'availability':
      return input.blocked === event.blocked ? input : { ...input, blocked: event.blocked };
    case 'conversation':
      return sameRows(input.conversation, event.messages)
        ? input
        : { ...input, conversation: event.messages };
    case 'queue':
      return afterList(input, event.rows);
    case 'observed':
      return afterStatus(input, event);
    case 'status-held':
      return event.until > (input.statusRetryAt ?? 0)
        ? { ...input, statusRetryAt: event.until }
        : input;
    case 'ended':
      return afterEnd(input, event);
    case 'pressed': {
      const { id, text, request, from, box } = event;
      if (!composer(input, now).canSend || input.messages.some((row) => row.id === id))
        return input;
      const sent = box ? input.messages.find((row) => row.id === input.inBox) : undefined;
      const kept = sent ? putAway(input, sent) : input;
      const delivery = { phase: 'sending' } as const;
      const doubled = request.kind === 'interrupt' && wasPutAway(kept, text);
      const pressed: OwnMessage = { id, text, request, from, delivery };
      const message = isNot(doubled ? { ...pressed, doubled } : pressed, waitingElsewhere(input));
      return { ...kept, retryAt: undefined, messages: [...kept.messages, message] };
    }
    case 'emptied':
      return input.inBox === undefined ? input : { ...input, inBox: undefined };
    case 'changed':
    case 'change-repeated':
    case 'change-answered':
    case 'change-discarded':
      return afterChange(input, event, now);
    default:
      return afterMessage(input, event, now);
  }
}

/** Brings the facts about each message together, whichever of them came last. */
function consistent(input: Input): Input {
  const next = input.messages.reduce((state, { id }) => withConversation(state, id), input);
  const boxed = next.messages.find(({ id }) => id === next.inBox);
  const inBox = boxed && leftToThePerson(boxed.delivery) ? next.inBox : undefined;
  const changes = next.changes.flatMap((change) => stillOpen(next, change));
  return { ...next, inBox, changes, messages: next.messages.map(withoutOthers) };
}

/** Whether the tab knows that the message is not this command. */
const isAnother = ({ others }: OwnMessage, commandId: string | undefined) =>
  others !== undefined && commandId !== undefined && others.includes(commandId);

const isNot = (message: OwnMessage, commands: readonly string[] = []): OwnMessage =>
  commands.length > 0
    ? { ...message, others: [...new Set([...(message.others ?? []), ...commands])] }
    : message;

/** Once a message has its answer, nothing is left to be told apart. */
function withoutOthers(message: InputMessage): InputMessage {
  if (!isOwn(message)) return message;
  const { others, doubled, ...answered } = message;
  return (others ?? doubled) && !isOpenMessage(message) ? answered : message;
}

function withConversation(input: Input, id: string): Input {
  const message = input.messages.find((row) => row.id === id);
  if (!message) return input;
  const { delivery } = message;
  if (delivery.phase !== 'accepted' && delivery.phase !== 'ended') {
    const shown = isOwn(message) && shownInterruption(input, message);
    if (!shown) return input;
    return withConversation(admitted(input, message, { commandId: shown }), id);
  }
  const shown = shownWith(input, delivery.commandId);
  if (!shown) return input;
  if (delivery.phase === 'ended') {
    // Only this end says something about a message that has started: nobody knows what it did.
    if (delivery.outcome !== 'uncertain') return without(input, message);
    const { text } = shown;
    return text === message.text ? input : replaced(input, message, { ...message, text });
  }
  if (delivery.started && message.text === '') return input;
  const { commandId, controlId } = delivery;
  const notice = delivery.notice === 'unknown' ? undefined : delivery.notice;
  const started: Accepted = { phase: 'accepted', commandId, controlId, notice, started: true };
  return replaced(input, message, { ...message, text: '', delivery: started });
}

/** An edit or a removal can only succeed while its message waits. */
function stillOpen(input: Input, change: QueueChange): QueueChange[] {
  const { commandId, text, phase } = change;
  const message = withCommand(input, commandId);
  const shown = shownWith(input, commandId);
  // After a reload it can have started although the conversation is not there yet. An edit can have
  // come before the server handed the message to the Agent. A removal has not, and says so.
  if (message?.delivery.phase === 'accepted' && !shown)
    return text === undefined && handedOver(message.delivery) && phase !== 'refused'
      ? [{ ...change, phase: 'refused', reason: undefined, retryAt: undefined }]
      : [change];
  // A removal has no use any more, and an edit that arrived is done.
  if (text === undefined || text === (shown ?? message)?.text) return [];
  // Only the conversation proves which text the message had.
  const next = shown ? 'refused' : phase === 'unconfirmed' ? 'unknown' : phase;
  if (next === phase && !change.anew) return [change];
  // Why it was refused before says nothing any more, because now it comes too late.
  const reason = change.anew ? undefined : change.reason;
  return [{ ...change, phase: next, reason, retryAt: undefined, anew: undefined }];
}

function afterMessage(input: Input, event: MessageEvent, now: number): Input {
  const message = input.messages.find(({ id }) => id === event.id);
  if (!message) return input;
  const { delivery } = message;
  if (event.type === 'returned')
    return canReturn(input, message) ? { ...input, inBox: message.id } : input;
  if (event.type === 'discarded') {
    if (delivery.phase !== 'accepted') return onItsWay(delivery) ? input : putAway(input, message);
    if (!delivery.notice) return input;
    // If it still waits, the list has to show it again, or it could not be removed any more.
    return without(input, message, {
      hidden: delivery.notice === 'unknown' ? 'until-listed' : 'for-good',
    });
  }
  if (!isOwn(message)) return input;
  const replace = (next: Partial<OwnMessage>) => replaced(input, message, { ...message, ...next });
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
      return delivery.phase === 'sending'
        ? replace({ id: nextKey(message.id), request: event.request })
        : input;
    case 'answered':
      return afterAnswer(input, message, event.result, event.byItself);
  }
}

/** While it may have arrived and the server can still tell, its text cannot go out anew. */
const canReturn = (input: Input, message: InputMessage) =>
  input.inBox === undefined &&
  mayGoOutAnew(message.delivery) &&
  textOf(input, message).trim() !== '';

function afterAnswer(
  input: Input,
  message: OwnMessage,
  result: MessageResult,
  byItself = false,
): Input {
  const { delivery } = message;
  if (result.state === 'accepted') {
    if (commandOf(message) !== undefined) return input;
    if (result.commandId === undefined) return without(input, message);
    return admitted(input, message, result);
  }
  if (byItself && result.state === 'unconfirmed') {
    const { reason } = result;
    const said =
      delivery.phase === 'unconfirmed' && reason !== undefined && reason !== delivery.reason
        ? { ...message, delivery: { ...delivery, reason } }
        : message;
    const next = isNot(said, result.others);
    return next === message ? input : replaced(input, message, next);
  }
  // An answer that comes late cannot take back what is known, and one that the page has asked for
  // by itself cannot end what a person has begun since.
  if (byItself ? delivery.phase !== 'unconfirmed' : !onItsWay(delivery)) return input;
  const { state, retryAt } = result;
  // Whatever the answer says about the message, a time that the server has named holds.
  const held = (next: Input) =>
    retryAt === undefined ? next : { ...next, retryAt: Math.max(retryAt, input.retryAt ?? 0) };
  if (state === 'unknown') {
    const unknown = { phase: 'unknown', because: result.because } as const;
    return held(replaced(input, message, { ...message, delivery: unknown }));
  }
  // An automatic question that finds nothing out leaves the reason that was there before.
  const known = delivery.phase === 'checking' ? delivery.reason : undefined;
  const reason = result.reason ?? known;
  const closed = result.state === 'refused' ? result.closed : undefined;
  const others = result.state === 'unconfirmed' ? result.others : undefined;
  const after = { ...message, delivery: { phase: state, reason, closed } } as const;
  return held(replaced(input, message, isNot(after, others)));
}

/** The command of a message of this tab. The server's list may have named it before. */
function admitted(input: Input, message: OwnMessage, by: AdmittedInput): Input {
  const { commandId, controlId } = by;
  // It ended before this answer came, and nothing was left to say about it. If the person put it
  // away as one from elsewhere, this message still says what became of it, with its text.
  const settled = input.settled.find((row) => row.commandId === commandId);
  if (settled && !settled.hidden && !settled.cancelled)
    return without(input, message, { commandId });
  const listed = withCommand(input, commandId);
  const known = settled?.cancelled
    ? ({ phase: 'ended', commandId, outcome: 'cancelled' } as const)
    : (listed?.delivery as Accepted | Ended | undefined);
  const delivery: Accepted | Ended =
    known?.phase === 'ended' ? known : { ...known, phase: 'accepted', commandId, controlId };
  const next = replaced(input, message, {
    ...message,
    text: listed?.text || message.text,
    delivery,
  });
  return {
    ...next,
    messages: next.messages.filter((row) => row !== listed),
    inBox: listed && input.inBox === listed.id ? message.id : input.inBox,
  };
}

/**
 * Two people or two tabs can send the same text, so only a command proves which message it is.
 * An interruption is the one exception, because the server has no way to look it up without
 * sending it again. It runs right after the response that it stopped, so it is the very next
 * message or it is not there. The same text from elsewhere in that place is taken for it, unless
 * the tab knew that message before the press. The server names its command, so a text without one
 * is something else. Gives the command.
 *
 * While another message of this tab can be that row, none is taken for it, or one of the two would
 * leave without a word. Only an answer of the server ends that. For an ordinary message the page
 * asks for one. Two equal interruptions wait until the person tries one again or puts it away.
 */
function shownInterruption(input: Input, message: OwnMessage) {
  const { text, from, delivery, doubled } = message;
  if (doubled || !from || !uncertain(delivery) || !isInterruption(message)) return undefined;
  const next = input.conversation.find(({ sequence }) => sequence > from.after);
  const { commandId } = next ?? {};
  if (!next || next.text !== text || commandId === undefined) return undefined;
  if (attributed(input, commandId)) return undefined;
  const mayBe = input.messages.filter((row) => isOwn(row) && mayBeRow(row, next));
  return mayBe.length === 1 && mayBe[0] === message ? commandId : undefined;
}

/** Whether nothing says that this message without an answer is not that row of the conversation. */
const mayBeRow = (message: OwnMessage, { text, sequence, commandId }: ShownMessage) =>
  isOpenMessage(message) &&
  message.text === text &&
  sequence > (message.from?.after ?? 0) &&
  !isAnother(message, commandId);

/**
 * Unconfirmed messages whose text just came into the conversation. Asking the server about them
 * gives the command, which settles the right one. If it does not know the key, that says nothing
 * about the row: after a new sign-in it does not find its own message.
 */
export function perhapsShown(before: Input, after: Input): readonly string[] {
  if (before.conversation === after.conversation) return [];
  const known = new Set(before.conversation.map(({ sequence }) => sequence));
  const added = after.conversation.filter(
    (row) => !known.has(row.sequence) && !attributed(after, row.commandId),
  );
  return after.messages
    .filter(
      (message) =>
        isOwn(message) &&
        isOrdinary(message) &&
        message.delivery.phase === 'unconfirmed' &&
        added.some((row) => mayBeRow(message, row)),
    )
    .map(({ id }) => id);
}

/**
 * Unconfirmed messages that may be a row of the list, which is left away for that. Only the answer
 * to a question about the key can bring it back, and every list that still names it asks for one.
 */
export const perhapsListed = (input: Input): readonly string[] =>
  [...perhapsOwn(input).values()]
    .filter((message) => message.delivery.phase === 'unconfirmed' && isOrdinary(message))
    .map(({ id }) => id);

/** Whether this tab knows which of its own messages the command is. */
function attributed({ messages, settled }: Input, commandId: string | undefined) {
  return (
    commandId !== undefined &&
    (settled.some((row) => row.own && row.commandId === commandId) ||
      messages.some((message) => isOwn(message) && commandOf(message) === commandId))
  );
}

function afterList(input: Input, rows: readonly QueueRow[]): Input {
  const listed = new Map(
    rows.map(({ commandId, text, ...row }, place) => [
      commandId,
      { text, waiting: { ...row, place } },
    ]),
  );
  const known = input.messages.map((message): InputMessage => {
    const { delivery } = message;
    if (delivery.phase !== 'accepted' || delivery.started) return message;
    // It is where its notice says, also if the list was read before the server handed it over.
    if (handedOver(delivery)) return message;
    const row = listed.get(delivery.commandId);
    if (!row)
      return delivery.waiting || !delivery.left
        ? { ...message, delivery: { ...delivery, waiting: undefined, left: true } }
        : message;
    // A list that was read before an edit was confirmed must not bring the old text back.
    if (delivery.waiting && delivery.waiting.revision > row.waiting.revision) return message;
    const { text, waiting } = row;
    if (text === message.text && same(delivery.waiting, waiting)) return message;
    const { commandId, controlId } = delivery;
    return { ...message, text, delivery: { phase: 'accepted', commandId, controlId, waiting } };
  });
  const isNew = (commandId: string) =>
    !withCommand(input, commandId) && !isSettled(input, commandId);
  const added = [...listed].flatMap(([commandId, { text, waiting }]): OtherMessage[] =>
    isNew(commandId)
      ? [{ id: commandId, text, delivery: { phase: 'accepted', commandId, waiting } }]
      : [],
  );
  return added.length === 0 && known.every((message, index) => message === input.messages[index])
    ? input
    : { ...input, messages: [...known, ...added] };
}

function afterStatus(
  input: Input,
  { commandId, notice }: Extract<InputEvent, { type: 'observed' }>,
): Input {
  const message = withCommand(input, commandId);
  if (!message) {
    // The list of reviews also names messages that this tab has never seen.
    if (notice !== 'review' || isSettled(input, commandId)) return input;
    const delivery: Accepted = { phase: 'accepted', commandId, notice };
    return { ...input, messages: [...input.messages, { id: commandId, text: '', delivery }] };
  }
  const { delivery } = message;
  if (delivery.phase !== 'accepted') return input;
  const { notice: known, waiting, started, unread } = delivery;
  const after = (next: Partial<Accepted>) =>
    replaced(input, message, { ...message, delivery: { ...delivery, ...next } });
  // A question without an answer takes back nothing that is known. It says so at a notice only.
  if (notice === 'unknown' && (known || waiting || started))
    return known && known !== 'unknown' && !unread ? after({ unread: true }) : input;
  if (known === notice && !unread) return input;
  // The Agent has it, so it waits no longer, whatever a list has said before.
  const gone = handedOver({ ...delivery, notice })
    ? { waiting: undefined, left: true as const }
    : {};
  return after({ notice, unread: undefined, ...gone });
}

function waitsStill(input: Input, { commandId }: QueueChange) {
  const delivery = withCommand(input, commandId)?.delivery;
  return delivery?.phase === 'accepted' && delivery.waiting !== undefined;
}

/** Whether this tab asked for its removal and was not refused. */
const removedHere = ({ changes }: Input, removed: string) =>
  changes.some(
    ({ commandId, text, phase }) =>
      commandId === removed && text === undefined && phase !== 'refused',
  );

function afterEnd(input: Input, event: Extract<InputEvent, { type: 'ended' }>): Input {
  const { commandId } = event;
  const message = withCommand(input, commandId);
  if (message?.delivery.phase !== 'accepted') return input;
  const { started } = message.delivery;
  // The conversation has all that can still be said about a message that has started.
  const unknown = started ? 'ran' : 'uncertain';
  const outcome = event.outcome === 'missing' ? unknown : event.outcome;
  if (outcome === 'ran') return without(input, message);
  if (started && outcome !== 'uncertain') return without(input, message);
  // Another client can also have sent it at once instead of its place in the list. That ends this
  // command the same way, and the status does not name the new one.
  if (outcome === 'cancelled') {
    if (removedHere(input, commandId)) return without(input, message);
    if (!isOwn(message) && !attributed(input, commandId))
      return without(input, message, { cancelled: true });
  }
  const delivery: Ended = { phase: 'ended', commandId, outcome };
  return replaced(input, message, { ...message, delivery });
}

function afterChange(input: Input, event: ChangeEvent, now: number): Input {
  if (event.type === 'changed') {
    const { key, commandId, text } = event;
    const waiting = takesChange(input, commandId, now);
    if (!waiting) return input;
    const earlier = input.changes.filter((row) => row.commandId === commandId);
    // The text of an edit that was not applied stays until the person puts it away or repeats it.
    const kept = earlier.filter(
      (row) => row.text !== undefined && !(row.anew && row.text === text),
    );
    if (text !== undefined && kept.length > 0) return input;
    const { responseId } = waiting;
    const { revision = waiting.revision } = event;
    const change = { key, commandId, responseId, revision, text, phase: 'sending' } as const;
    const others = input.changes.filter((row) => !earlier.includes(row));
    return { ...input, changes: [...others, ...kept, change] };
  }
  const change = input.changes.find(({ key }) => key === event.key);
  if (!change) return input;
  const replace = (...next: QueueChange[]): Input => ({
    ...input,
    changes: input.changes.flatMap((row) => (row === change ? next : [row])),
  });
  switch (event.type) {
    case 'change-repeated':
      return change.phase === 'unconfirmed' && !isAhead(change.retryAt, now)
        ? replace({ ...change, phase: 'sending', reason: undefined, retryAt: undefined })
        : input;
    case 'change-discarded':
      // This ends the wait for a named time too. The server can refuse again, and with a wrong
      // clock on this computer there would be no other way out.
      return change.phase === 'sending' ? input : replace();
    case 'change-answered': {
      if (change.phase !== 'sending') return input;
      const { result } = event;
      // If the message has gone on meanwhile, nobody can edit it any more, and the text stays here.
      if (result.state === 'withdrawn')
        return waitsStill(input, change) ? replace() : replace({ ...change, phase: 'refused' });
      if (result.state === 'applied') return applied(replace(), change, result.revision);
      const { state, ...why } = result;
      return replace({ ...change, reason: undefined, retryAt: undefined, ...why, phase: state });
    }
  }
}

/** The row of a message that a new edit or removal can go out for now. */
function takesChange(input: Input, commandId: string, now: number): Waiting | undefined {
  const delivery = withCommand(input, commandId)?.delivery;
  const waiting = delivery?.phase === 'accepted' ? delivery.waiting : undefined;
  if (!waiting || waiting.locked) return undefined;
  const earlier = input.changes.filter((row) => row.commandId === commandId);
  return earlier.some((row) => isOpen(row) || isAhead(row.retryAt, now)) ? undefined : waiting;
}

/**
 * What a person can do about an edit or a removal that nobody has applied. One without an answer
 * can go out again whatever became of its message, because it is the identical request, and only its
 * answer ends it. A refused edit goes out as a new one, so its message has to take it.
 */
export function changeActions(input: Input, change: QueueChange, now: number) {
  const { phase, anew, commandId, retryAt } = change;
  return {
    repeat: anew
      ? takesChange(input, commandId, now) !== undefined
      : phase === 'unconfirmed' && !isAhead(retryAt, now),
    discard: phase === 'refused' || phase === 'unknown',
  };
}

function applied(
  input: Input,
  { commandId, revision, text }: QueueChange,
  next = revision + 1,
): Input {
  const message = withCommand(input, commandId);
  if (!message) return input;
  if (text === undefined) return without(input, message);
  const { delivery } = message;
  if (delivery.phase !== 'accepted') return replaced(input, message, { ...message, text });
  const { waiting, started } = delivery;
  // The conversation, or a list that was read later, knows the text better.
  if (started || (waiting && waiting.revision >= next)) return input;
  return replaced(input, message, {
    ...message,
    text,
    delivery: { ...delivery, waiting: waiting && { ...waiting, revision: next } },
  });
}

/**
 * Whether the identical request may go out again after the server said it does not know the
 * key. The order is: ask the server, read the conversation, call this, send. A route that keeps
 * the key for the person needs neither until its time is over.
 *
 * Within one sign-in the server admits a key once, so there it is always safe. The case behind
 * the conversation is a sign-in with another browser. It starts a new sign-in on the server, this
 * tab does not notice, and the server no longer finds the first copy. If that copy ran, the
 * conversation shows it. If it still waited, the server ended it together with its sign-in.
 */
export function repeatable(
  input: Input,
  id: string,
  signIn: string,
  now: number,
): true | UnknownReason {
  const message = input.messages.filter(isOwn).find((row) => row.id === id);
  if (!message?.from) return 'not-recorded';
  if (message.from.keptUntil !== undefined && now < message.from.keptUntil) return true;
  if (message.from.signIn !== signIn) return 'signed-in-again';
  const { after } = message.from;
  return input.conversation.some((row) => row.sequence > after && !attributed(input, row.commandId))
    ? 'moved-on'
    : true;
}

/** What a reload keeps. The rest is read from the server again. */
export type SavedInput = Pick<Input, 'retryAt' | 'messages' | 'inBox' | 'changes' | 'settled'>;

/** To be written after every change, because a page can go away at any moment. */
export function savedInput({ retryAt, messages, inBox, changes, settled }: Input): SavedInput {
  return { retryAt, messages, inBox, changes, settled };
}

/** A new page. It never gets the answers to the requests of the page before it. */
export function restoredInput(saved: SavedInput): Input {
  const result = { state: 'unconfirmed' } as const;
  const lost: InputEvent[] = [
    ...saved.messages.map(({ id }) => ({ type: 'answered', id, result }) as const),
    ...saved.changes.map(({ key }) => ({ type: 'change-answered', key, result }) as const),
  ];
  return lost.reduce(
    (input, event) => changeInput(input, event, 0),
    consistent({ ...noInput, ...saved }),
  );
}

export interface Composer {
  readonly canSend: boolean;
  readonly because?: 'blocked' | 'under-way' | 'wait';
  /** The one time that the text names and that the button waits for. */
  readonly retryAt?: number;
  readonly text?: string;
}

/** A screen gives no `now`, because `useCurrentInput` has already taken out what is over. */
const isAhead = (time: number | undefined, now = -Infinity): time is number =>
  time !== undefined && now < time;

/** The server has named this time for sending or for questions, and nothing is asked before it. */
export const heldUntil = ({ retryAt, statusRetryAt }: Input) =>
  Math.max(retryAt ?? 0, statusRetryAt ?? 0);

/** Whether another message can be sent. One without a known answer never prevents it. */
export function composer({ blocked, messages, retryAt }: Input, now?: number): Composer {
  if (blocked) return { canSend: false, because: 'blocked' };
  if (messages.some(underWay)) return { canSend: false, because: 'under-way' };
  return isAhead(retryAt, now)
    ? { canSend: false, because: 'wait', retryAt, text: retrySentence(retryAt) }
    : { canSend: true };
}

export type WaitingMessage = InputMessage & { readonly waiting: Waiting };

/** No list has named it yet, so nobody can change it. It comes after all that are listed. */
const unlisted: Waiting = { responseId: '', revision: 0, place: Infinity, locked: true };

/** What the page of the owner knows about the list of what waits. */
export interface QueueView {
  /** The server has one, and the page shows it. */
  readonly list?: boolean;
  /** The first message that waits runs without anything else that has to happen first. */
  readonly startsNext?: boolean;
}

/**
 * Every message at most once: those that wait, in the order in which they will run, and the
 * others about which there is something to say. With `startsNext` the first one is among the
 * others, as a message that was sent: see `nextMessage.ts`.
 */
export function onScreen(input: Input, { list = false, startsNext = false }: QueueView = {}) {
  const rows = input.messages.map((row) => ({ row, waiting: waitingOf(input, row, list) }));
  const inOrder = rows
    .flatMap(({ row, waiting }): WaitingMessage[] => {
      // Without the list its status is often out of reach too. That is no news about the message.
      const known = waiting === unlisted ? withoutNotice(row) : row;
      return waiting ? [{ ...known, waiting }] : [];
    })
    .sort((left, right) => Math.sign(left.waiting.place - right.waiting.place) || 0);
  const next = startsNext ? nextToRun(input, inOrder[0]) : undefined;
  const same = perhapsOwn(input);
  const withText = <Row extends InputMessage>(row: Row) => ({ ...row, text: textOf(input, row) });
  return {
    waiting: inOrder.filter(({ id }) => id !== next && !same.has(id)).map(withText),
    others: rows.flatMap(({ row, waiting }): InputMessage[] => {
      const { delivery, id } = row;
      if (id === next) return [withText(withoutPlace(row))];
      if (waiting) return [];
      if (delivery.phase !== 'accepted' || delivery.notice) return [withText(row)];
      // One from elsewhere is in no list for a moment, until the server says why.
      return !delivery.started && isOwn(row) ? [withText(row)] : [];
    }),
  };
}

/**
 * Its row in the list. A message waits from its acceptance on, until a list no longer names it or
 * the conversation shows it. With an open edit or removal it stays there until its start or its
 * end is known, because that is where the person looks for the answer.
 */
function waitingOf(input: Input, message: InputMessage, list: boolean): Waiting | undefined {
  const { delivery } = message;
  if (delivery.phase !== 'accepted' || delivery.started) return undefined;
  const { commandId, waiting, left } = delivery;
  if (waiting) return waiting;
  const open = input.changes.find((row) => row.commandId === commandId && isOpen(row));
  // One that has left the list is the next one, if it has not begun.
  if (open)
    return { responseId: open.responseId, revision: open.revision, place: -1, locked: true };
  if (!list || left || !isOwn(message) || perhapsRepeated(input, message)) return undefined;
  // The other two never wait: they come into the reply that runs, or take its place.
  return isOrdinary(message) ? unlisted : undefined;
}

/**
 * The list can name a message of this tab whose request has no answer. Only the answer tells that
 * both are one. Until then the text would stand on the screen twice, and "Remove" could take away
 * the message that the page still asks about. So the row stays away for as long as an answer can
 * come. It is none of those that the message is known not to be, nor one that somebody is changing
 * here. Gives the message for each such row.
 */
function perhapsOwn({ messages, changes }: Input): ReadonlyMap<string, OwnMessage> {
  const found = new Map<string, OwnMessage>();
  // The later one knew more of them at its press, so it chooses first.
  for (const own of [...messages].reverse()) {
    const { text, delivery } = own;
    if (!isOwn(own) || !(onItsWay(delivery) || delivery.phase === 'unconfirmed')) continue;
    // It comes into the reply that runs, so no list ever names it.
    if (own.request.kind === 'steer') continue;
    const row = messages.find(
      (other) =>
        !isOwn(other) &&
        other.text === text &&
        placeOf(other) !== undefined &&
        !found.has(other.id) &&
        !isAnother(own, other.id) &&
        !changes.some(({ commandId }) => commandId === other.id),
    );
    if (row) found.set(row.id, own);
  }
  return found;
}

/**
 * Only these can be looked for by their key. An interruption has no question for what became of it.
 * Its repeated request is answered with its receipt, and that needs a person.
 */
export const isOrdinary = (message: OwnMessage): message is OrdinaryMessage =>
  message.request.kind === 'message' || message.request.kind === 'answer';

/** On its way or taken, so nobody has to decide anything about it. */
export const isSent = ({ delivery }: InputMessage) =>
  delivery.phase === 'sending' || (delivery.phase === 'accepted' && !delivery.notice);

/** Whether the Agent has begun with a message of this tab, and nobody has told its end yet. */
export const hasStarted = ({ messages }: Input) =>
  messages.some(
    (message) =>
      isOwn(message) && message.delivery.phase === 'accepted' && message.delivery.started,
  );

/** Whether a message can still start a turn that the conversation does not show yet. */
export const mayStart = ({ messages }: Input) =>
  messages.some(({ delivery }) =>
    delivery.phase === 'accepted'
      ? !delivery.started && !handedOver(delivery)
      : onItsWay(delivery) || delivery.phase === 'unconfirmed',
  );

/** Whether the text was in the message box. A suggested answer is usually pressed, not written. */
export const wasWritten = (request: MessageRequest) =>
  request.kind !== 'answer' || request.written === true;

/** The latest message of this tab that chose a suggestion for this answer of the Agent. */
export const answerTo = ({ messages }: Input, to: AnswerContext) =>
  messages
    .filter(
      ({ request }) =>
        request?.kind === 'answer' &&
        request.answer.turn_sequence === to.turn_sequence &&
        request.answer.answer_sequence === to.answer_sequence,
    )
    .at(-1);

/**
 * An open edit or removal is shown at its row in the list, so that message stays there. So does one
 * whose list and status are both out of reach, because nobody knows whether it runs next.
 */
function nextToRun(
  { changes, messages }: Input,
  first: WaitingMessage | undefined,
): string | undefined {
  const { delivery } = messages.find(({ id }) => id === first?.id) ?? {};
  if (!first || !isOwn(first) || delivery?.phase !== 'accepted' || delivery.notice)
    return undefined;
  return changes.some(({ commandId }) => commandId === delivery.commandId) ? undefined : first.id;
}

const placeOf = ({ delivery }: InputMessage) =>
  delivery.phase === 'accepted' ? delivery.waiting?.place : undefined;

const withoutPlace = (message: InputMessage) => withDelivery(message, { waiting: undefined });
const withoutNotice = (message: InputMessage) => withDelivery(message, { notice: undefined });
function withDelivery(message: InputMessage, next: Partial<Accepted>): InputMessage {
  const { delivery } = message;
  return delivery.phase === 'accepted'
    ? { ...message, delivery: { ...delivery, ...next } }
    : message;
}

export interface MessageView {
  /** Whether the text stands nowhere else on the page. */
  readonly showsText: boolean;
  /** The word under the message. */
  readonly status: string;
  /** It did not run, and nobody wanted that. A doubt is no failure, and neither is a removal. */
  readonly failed?: true;
  /** Stands at the message, so that nobody can take it for another one. */
  readonly text?: string;
  readonly actions: readonly {
    /** The event that a press reports, except for `status`. That one is `askForEnd`. */
    readonly type: 'asked' | 'returned' | 'discarded' | 'status';
    readonly label: string;
    readonly enabled: boolean;
  }[];
}

const failures = new Set<EndedInput>(['expired', 'unsent', 'failed', 'access', 'setup']);

const unknownReasons: Record<UnknownReason, string> = {
  'signed-in-again': 'You signed in again after sending it.',
  'moved-on': 'The conversation has other messages since then.',
  'key-taken': 'The server may already have received it.',
  'not-recorded': 'This tab has no complete record of it.',
};

/** The other words are those of the list of waiting messages. */
const outcomeText: Readonly<Record<EndedInput | Notice, string>> = {
  ...queuedOutcomeText,
  cancelled: 'Removed before it started',
  uncertain:
    'We can’t tell what the Agent did with this message. Check the conversation before you send it again.',
};

const NOT_REMOVED = 'This message was not removed.';
export const STATUS_UNREAD = 'Its status could not be read just now.';
/** The message can still run, so this must not look like taking it back. */
const dismissal = '“Dismiss” hides it here and does not take it back.';

const removalRefused = ({ changes }: Input, refused: string) =>
  changes.some(
    ({ commandId, text, phase }) =>
      commandId === refused && text === undefined && phase === 'refused',
  );

/** Everything a screen says and offers about one message. */
export function messageView(input: Input, message: InputMessage, now?: number): MessageView {
  return {
    showsText: input.inBox !== message.id && !perhapsRepeated(input, message),
    ...outcome(input, message, now),
  };
}

/**
 * Since the press, the text of an accepted message has come into the conversation, without the
 * command it is from. Until that is known, a second copy would look like a message that was sent
 * twice. If this tab had no conversation at the press, nobody knows what came later.
 */
function perhapsRepeated({ conversation }: Input, message: InputMessage) {
  if (!isOwn(message) || message.delivery.phase !== 'accepted' || !message.from?.after)
    return false;
  const { text, from } = message;
  return conversation.some(
    (row) => row.text === text && row.commandId === undefined && row.sequence > from.after,
  );
}

function outcome(
  input: Input,
  message: InputMessage,
  now: number | undefined,
): Omit<MessageView, 'showsText'> {
  const { delivery } = message;
  const discard = { type: 'discarded', label: 'Dismiss', enabled: true } as const;
  // A text that is back in the message box can be sent, changed or deleted there.
  const inBox = input.inBox === message.id;
  const restore = {
    type: 'returned',
    label: 'Restore to draft',
    enabled: canReturn(input, message),
  } as const;
  const decide: MessageView['actions'] = inBox
    ? []
    : [...(mayGoOutAnew(delivery) ? [restore] : []), discard];
  switch (delivery.phase) {
    case 'sending':
      return { status: 'Sending…', actions: [] };
    case 'checking':
      return {
        status: 'Checking whether your message arrived…',
        text: delivery.reason,
        actions: [],
      };
    case 'accepted': {
      if (!delivery.notice) return { status: delivery.waiting ? 'Queued' : 'Sent', actions: [] };
      const retryAt = heldUntil(input) || undefined;
      const held = isAhead(retryAt, now);
      return {
        status: outcomeText[delivery.notice],
        text: [
          removalRefused(input, delivery.commandId) && NOT_REMOVED,
          delivery.unread && STATUS_UNREAD,
          held && retrySentence(retryAt),
          dismissal,
        ]
          .filter(Boolean)
          .join(' '),
        actions: [{ type: 'status', label: 'Refresh status', enabled: !held }, discard],
      };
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
          ...(inBox ? [] : [dismissal]),
        ].join(' '),
        actions: decide,
      };
    case 'refused':
      return {
        status: 'Not sent',
        failed: true,
        text: delivery.reason,
        actions: decide,
      };
    case 'ended':
      return {
        status: outcomeText[delivery.outcome],
        failed: failures.has(delivery.outcome) || undefined,
        actions: decide,
      };
    default:
      return delivery satisfies never;
  }
}
