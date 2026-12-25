/**
 * The way of one message to the server: what is asked, read and sent, and in which order.
 * The two protocols differ in their requests only.
 */
import { ApiError, type V2CommandStatus } from '@cma/client';
import { commandAnswer } from '../../vocabulary/commandAnswer';
import { limitMessage } from '../../vocabulary/limits';
import { MESSAGE_NOT_SENT, MESSAGE_REFUSED, messageError } from '../controllerError';
import { isIdentityChanged } from '../transport/identity';
import { commandOutcome, type QueuedInputOutcome } from '../transport/queuedCommandOutcomes';
import {
  heldUntil,
  isOrdinary,
  nextKey,
  repeatable,
  waitingElsewhere,
  wasWritten,
  type AdmittedInput,
  type EndedInput,
  type Input,
  type InputEvent,
  type MessageRequest,
  type MessageResult,
  type OrdinaryMessage,
  type OwnMessage,
  type UnknownReason,
} from './input';
import { requireLength } from './messageLength';

type Refused = Extract<MessageResult, { state: 'refused' }>;
type Unanswered = Extract<MessageResult, { state: 'unconfirmed' | 'unknown' }>;

/** Nothing was admitted, and the request that had to follow never left this page. */
export class FollowingRequestNotSentError extends Error {
  constructor(cause: unknown) {
    super(MESSAGE_NOT_SENT, { cause });
    this.name = 'FollowingRequestNotSentError';
  }
}

/** The message can have run before, so its press ends without another request. */
class EarlierCopyError extends Error {
  constructor(readonly because: UnknownReason) {
    super(because);
    this.name = 'EarlierCopyError';
  }
}

/** The server has the message and cannot name what it started, because it has not started yet. */
export class MessageNotStartedError extends Error {
  constructor() {
    super('CMA has this message, but the Agent has not started it yet.');
    this.name = 'MessageNotStartedError';
  }
}

export interface InputServer {
  /** The command that the key created, or nothing if the server does not know the key. */
  readonly find?: (message: OrdinaryMessage) => Promise<string | undefined>;
  /**
   * How long the server answers a repeated key with its first answer after a new sign-in too.
   * Within one sign-in there is no limit.
   */
  readonly keepsKeyMs?: number;
  /** Reads the conversation to its present end and reports it. */
  readonly refresh: () => Promise<void>;
  /**
   * Asks the server who is signed in, before every request, because also a question holds the
   * text of the message. Fails for another account.
   */
  readonly check: () => Promise<void>;
  /** Fails if this person may not write to the Agent now. A question needs no such right. */
  readonly requireAccess?: () => Promise<void>;
  /** Why the Agent takes no message, if the page already knows that it has stopped. */
  readonly stopped?: () => string | undefined;
  /**
   * Makes one request, the identical one for the same message every time, and gives what the
   * server admitted, or nothing if the route names no command. It fails with the answer to that
   * request, never with the one to a question. If nothing was admitted and the press goes on as
   * another request, `rekeyed` gives its key. It fails if the first request may have had a copy.
   */
  readonly submit: (
    message: OwnMessage,
    rekeyed: (request: MessageRequest) => Promise<string>,
  ) => Promise<AdmittedInput | undefined>;
}

export interface InputOwner {
  readonly state: () => Input;
  /**
   * Takes a press and says whether it starts a request. The caller sends only then. It fails if
   * the browser cannot save the message. Only an automatic question goes on without that.
   */
  readonly request: (press: InputPress) => boolean;
  /**
   * Never fails, whatever a listener or the storage of the browser does. An answer of the server
   * comes once, and without it the message would stay "Sending…" and hold the message box.
   */
  readonly report: (event: InputEvent) => void;
  /** The sign-in that this browser knows about now. */
  readonly signIn: () => string;
  /** Puts a text that was not sent back into the message box, if the box is empty. */
  readonly restore: (text: string) => boolean;
  /** This tab belongs to another account now. Nothing of the one before stays in memory. */
  readonly accountChanged: () => void;
}

export type InputPress = Extract<
  InputEvent,
  { type: 'pressed' | 'asked' | 'changed' | 'change-repeated' }
>;
type Pressed = Omit<Extract<InputEvent, { type: 'pressed' }>, 'type'>;

/**
 * Gives nothing if the press was not taken, and fails if the text is too long or the browser cannot
 * save it. Then the text belongs in the message box still. Otherwise the message is saved, and the
 * result ends when the server has answered.
 */
export function sendMessage(owner: InputOwner, server: InputServer, pressed: Pressed) {
  requireLength(pressed.text);
  const { keepsKeyMs } = server;
  const from = keepsKeyMs ? { ...pressed.from, keptUntil: Date.now() + keepsKeyMs } : pressed.from;
  if (!owner.request({ type: 'pressed', ...pressed, from })) return undefined;
  return submit(owner, server, pressed.id, 'none');
}

/** For a person. Sends the same request again, but only if the first one never arrived. */
export async function continueMessage(owner: InputOwner, server: InputServer, id: string) {
  if (!owner.request({ type: 'asked', id })) return;
  const message = inPhase(owner, id, 'checking');
  if (!message) return;
  try {
    await server.check();
    const commandId = isOrdinary(message) ? await server.find?.(message) : undefined;
    if (commandId !== undefined) {
      owner.report({ type: 'answered', id, result: { state: 'accepted', commandId } });
      return;
    }
    await server.refresh();
  } catch (error) {
    if (isIdentityChanged(error)) return owner.accountChanged();
    owner.report({ type: 'answered', id, result: await unanswered(error, server) });
    return;
  }
  const answer = repeatable(owner.state(), id, owner.signIn(), Date.now());
  if (answer !== true) {
    owner.report({ type: 'answered', id, result: { state: 'unknown', because: answer } });
    return;
  }
  owner.report({ type: 'repeated', id });
  await submit(owner, server, id, 'unanswered');
}

/**
 * Without a person, so it only asks and never sends. Nothing on the screen says that it runs. Gives
 * whether the server has answered, and fails with what went wrong instead. "Not started yet" is
 * shown, but the next question can say more. If another one about the message is under way, this one
 * is not asked.
 */
export async function checkMessage(
  owner: InputOwner,
  server: InputServer,
  id: string,
): Promise<boolean> {
  const message = inPhase(owner, id, 'unconfirmed');
  if (!server.find || !message || !isOrdinary(message)) return false;
  const { result, failure } = (await whetherArrived(owner, server, message)) ?? {};
  const early = failure instanceof MessageNotStartedError;
  if (failure !== undefined && !early) throw failure;
  if (result) owner.report({ type: 'answered', id, result, byItself: true });
  return result !== undefined && !early;
}

/** The same right after a request without an answer. It belongs to that press, so it is shown. */
async function checkAtOnce(owner: InputOwner, server: InputServer, id: string) {
  const message = inPhase(owner, id, 'unconfirmed');
  if (!server.find || !message || !isOrdinary(message)) return;
  if (!owner.request({ type: 'asked', id, automatic: true })) return;
  const { result } = (await whetherArrived(owner, server, message)) ?? {};
  if (result) owner.report({ type: 'answered', id, result });
}

/** Nothing if another account has answered. `failure` says why the question has no answer yet. */
async function whetherArrived(
  owner: InputOwner,
  server: InputServer,
  message: OrdinaryMessage,
): Promise<{ readonly result: MessageResult; readonly failure?: unknown } | undefined> {
  try {
    await server.check();
    // The server has these. If it does not know the key now, the message is none of them, unless
    // the person has signed in again since. Then it may be one, and stand there twice until the
    // server has ended it.
    const others = waitingElsewhere(owner.state());
    const commandId = await server.find?.(message);
    if (commandId !== undefined) return { result: { state: 'accepted', commandId } };
    return { result: { state: 'unconfirmed', others: others.length > 0 ? others : undefined } };
  } catch (error) {
    if (isIdentityChanged(error)) return void owner.accountChanged();
    const result = await unanswered(error, server);
    return { result, failure: result.state === 'unconfirmed' ? error : undefined };
  }
}

function inPhase({ state }: InputOwner, id: string, phase: OwnMessage['delivery']['phase']) {
  return state().messages.find(
    (message): message is OwnMessage => message.id === id && message.delivery.phase === phase,
  );
}

/**
 * Whether an earlier attempt still has no answer. Then no error can refuse the message, not even
 * under its next key: a page that was closed at the wrong moment may have used that one too.
 */
type Earlier = Parameters<typeof commandAnswer>[1];

async function submit(owner: InputOwner, server: InputServer, pressed: string, earlier: Earlier) {
  const message = inPhase(owner, pressed, 'sending');
  if (!message) return;
  let id = pressed;
  let sent = false;
  /** The time that it names holds whatever the reading after it finds, and counts from here. */
  let first: { readonly error: unknown; readonly refusal: Refused } | undefined;
  let result: MessageResult;
  try {
    await server.requireAccess?.();
    await server.check();
    sent = true;
    const rekeyed = async (request: MessageRequest) => {
      await requireNoCopy(owner, server, id, earlier);
      owner.report({ type: 'rekeyed', id, request });
      id = nextKey(id);
      return id;
    };
    const admitted = await server.submit(message, rekeyed).catch(async (error: unknown) => {
      const refusal = refused(error, earlier, sent, server);
      if (refusal) {
        first = { error, refusal };
        await requireNoCopy(owner, server, id, earlier);
      }
      throw error;
    });
    result = { state: 'accepted', ...admitted };
  } catch (error) {
    if (isIdentityChanged(error)) return owner.accountChanged();
    let failed: Refused | Unanswered;
    if (first && first.error === error) failed = first.refusal;
    else {
      failed = refused(error, earlier, sent, server) ?? (await unanswered(error, server));
      const retryAt = Math.max(first?.refusal.retryAt ?? 0, failed.retryAt ?? 0);
      if (retryAt > 0) failed = { ...failed, retryAt };
    }
    if (failed.state === 'refused' && isClosed(message, error))
      failed = { ...failed, closed: true };
    result = failed;
  }
  owner.report({ type: 'answered', id, result });
  // A time that the server has named holds for this question too. The page asks after it.
  if (result.state === 'unconfirmed' && heldUntil(owner.state()) <= Date.now())
    await checkAtOnce(owner, server, id);
  const left = inPhase(owner, id, 'refused');
  if (left && wasWritten(left.request) && owner.restore(left.text))
    owner.report({ type: 'returned', id });
}

/**
 * After the server refused to repeat a request. It looks for the key within the present sign-in
 * only, and the first copy can belong to an earlier one. By now that copy has run, or it has ended
 * with its sign-in and never will. Before the refusal it could still do either, so only a
 * conversation that is read afterwards tells.
 */
async function requireNoCopy(owner: InputOwner, server: InputServer, id: string, earlier: Earlier) {
  if (earlier === 'none') return;
  try {
    await server.refresh();
  } catch (error) {
    throw isIdentityChanged(error) ? error : new FollowingRequestNotSentError(error);
  }
  const answer = repeatable(owner.state(), id, owner.signIn(), Date.now());
  if (answer !== true) throw new EarlierCopyError(answer);
}

/** The conversation went on, or the server does not know suggested answers. */
const closing = new Set([
  'agent_command_not_admissible',
  'agent_not_ready',
  'invalid_answer_context',
  'responses_field_unsupported',
]);
const isClosed = ({ request }: OwnMessage, error: unknown) =>
  request.kind === 'answer' && error instanceof ApiError && closing.has(error.code ?? '');

/** The request may have arrived. A question about it that fails ends the same way. */
async function unanswered(error: unknown, server: InputServer): Promise<Unanswered> {
  if (error instanceof EarlierCopyError) return { state: 'unknown', because: error.because };
  if (commandAnswer(error, 'unanswered') === 'key-taken') {
    // Neither this key nor a new one can help. The conversation may show what happened.
    await server.refresh().catch(() => undefined);
    return { state: 'unknown', because: 'key-taken' };
  }
  if (error instanceof MessageNotStartedError)
    return { state: 'unconfirmed', reason: error.message };
  const answer = answerIn(error);
  return { state: 'unconfirmed', ...(answer instanceof ApiError ? stated(answer) : {}) };
}

/** What the server said, also if that was to a question on the way to a request that stayed here. */
const answerIn = (error: unknown) =>
  error instanceof FollowingRequestNotSentError ? error.cause : error;

/** The server answers so if the Agent has stopped, but not only then. */
const perhapsStopped = new Set(['agent_command_not_admissible', 'agent_not_ready']);

/** Always with a reason, because the person has to decide what to do with the text. */
function refused(
  error: unknown,
  earlier: Earlier,
  sent: boolean,
  { stopped }: Pick<InputServer, 'stopped'>,
): Refused | undefined {
  const certain =
    !sent || error instanceof FollowingRequestNotSentError
      ? earlier === 'none'
      : commandAnswer(error, earlier) === 'refused';
  if (!certain) return;
  if (error instanceof ApiError) {
    const { reason = MESSAGE_REFUSED, retryAt } = stated(error);
    const known = perhapsStopped.has(error.code ?? '') ? stopped?.() : undefined;
    return { state: 'refused', reason: known ?? reason, retryAt };
  }
  const answer = answerIn(error);
  const retryAt = answer instanceof ApiError ? stated(answer).retryAt : undefined;
  return { state: 'refused', reason: messageError(error), retryAt };
}

/** The text and the button follow the same time. The server's own words are not for a person. */
export function stated(error: ApiError) {
  const retryAt = error.retryAfterMs === undefined ? undefined : Date.now() + error.retryAfterMs;
  const text = limitMessage(error, retryAt) ?? messageError(error);
  return { reason: text === error.message ? undefined : text, retryAt };
}

type End = EndedInput | 'ran';

/** Every final status has an end here. Without one, a message would say "Sent" for good. */
const ends: Record<QueuedInputOutcome['kind'], End | undefined> = {
  completed: 'ran',
  // It failed after its start, and the conversation says so.
  delivered: 'ran',
  cancelled: 'cancelled',
  expired: 'expired',
  unsent: 'unsent',
  failed: 'failed',
  uncertain: 'uncertain',
  review: 'uncertain',
  access: 'access',
  setup: 'setup',
  unknown: undefined,
  checking: undefined,
  waiting: undefined,
  starting: undefined,
  running: undefined,
};

/** What the status of an accepted message says: how it ended, or what it waits for. */
export function statusEvent(commandId: string, status: V2CommandStatus): InputEvent {
  const { kind, terminal } = commandOutcome(status);
  // One that has started was stopped, and the conversation says so.
  const stopped = kind === 'cancelled' && status.turn_sequence !== null;
  const outcome = stopped ? 'ran' : terminal ? ends[kind] : undefined;
  if (outcome) return { type: 'ended', commandId, outcome };
  const notice = kind === 'review' || kind === 'uncertain' ? kind : undefined;
  return { type: 'observed', commandId, notice };
}

/** What is asked about an accepted message. The older protocol has no such question. */
export interface StatusServer extends Pick<InputServer, 'check'> {
  readonly status: (commandId: string) => Promise<V2CommandStatus>;
  /**
   * Whether this person can read the Agent now. It has to begin a read after the call: an earlier
   * one can be older than the loss of access, and a message that still runs would get an end.
   */
  readonly readable: () => Promise<boolean>;
}

/**
 * Asks once what became of an accepted message. The caller repeats it until the message has an
 * end. Without an answer the message stays as it is, and it says so if it stands on the page.
 * `pressed`: a person waits for the answer. Then it also says so if this person may not ask now,
 * which is no news about the message otherwise.
 */
export async function askForEnd(
  owner: Pick<InputOwner, 'report' | 'accountChanged'>,
  server: StatusServer,
  commandId: string,
  pressed = false,
) {
  let answer = await statusOf(owner, server, commandId);
  if (answer === 'not found') {
    // The server says the same about a command that it does not know and about an Agent that
    // this person may not read now. Access can also be back since then, so it is asked again.
    const readable = await server.readable().catch(() => false);
    answer = readable ? await statusOf(owner, server, commandId) : 'no access';
  }
  if (answer === 'not found') answer = { type: 'ended', commandId, outcome: 'missing' };
  if (answer === 'no access')
    answer = pressed ? { type: 'observed', commandId, notice: 'unknown' } : undefined;
  if (answer) owner.report(answer);
}

/** Nothing if another account has answered. */
async function statusOf(
  owner: Pick<InputOwner, 'accountChanged'>,
  server: StatusServer,
  commandId: string,
): Promise<InputEvent | 'not found' | 'no access' | undefined> {
  try {
    await server.check();
    return statusEvent(commandId, await server.status(commandId));
  } catch (error) {
    if (isIdentityChanged(error)) return void owner.accountChanged();
    const status = error instanceof ApiError ? error.status : undefined;
    if (status === 404) return 'not found';
    if (status === 401 || status === 403) return 'no access';
    return { type: 'observed', commandId, notice: 'unknown' };
  }
}
