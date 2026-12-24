import {
  ApiError,
  CmaError,
  ProtocolError,
  ResponseObserverError,
  SandboxFundingError,
  serverDelay,
} from '@cma/client';
import type { CmaWebClient } from '../../api/client';
import { statusSentence } from '../../vocabulary/errors';
import {
  limitMessage,
  recheckSentence,
  retryDeadline,
  retrySentence,
} from '../../vocabulary/limits';
import { fundingSentence } from '../fundingActionMessage';
import { commandAnswer, endedWithError } from './commandAnswer';
import type { CommandSpec, Kept } from './spec';

/** The refusal was about billing. Its text holds only while the page has the same billing state. */
interface Billing {
  readonly scope: object | undefined;
  readonly message: string;
}

/** Nothing happened, and nothing will. */
export interface Refused {
  readonly state: 'refused';
  readonly code?: string;
  /** The part of the input that the server did not accept, in the words of the server. */
  readonly field?: string;
  /** What else the server said, for example which accounts are missing. Decode it before use. */
  readonly details?: Readonly<Record<string, unknown>>;
  readonly message: string;
  readonly billing?: Billing;
  /** When the server accepts another attempt, if it said so. */
  readonly retryAt?: number;
}

/** It may have happened. */
export interface Uncertain {
  readonly state: 'uncertain';
  readonly message: string;
  readonly billing?: Billing;
  readonly retryAt?: number;
  /**
   * This cannot do the work twice. `check` only looks. `repeat` sends the same request with the
   * same key. It is missing if neither can tell anything any more.
   */
  readonly safe?: 'check' | 'repeat';
  /**
   * A person can also give up the question. That is possible as soon as one attempt to settle it
   * brought no result, whatever the reason was. The page cannot know which answers pass by
   * themselves, so it does not guess, and the safe action stays beside it.
   */
  readonly restart: boolean;
  /**
   * The same request can bring nothing more: the server knows its key from another request, or
   * has answered the first one with this error, which it stores. The error is the result if a look
   * finds nothing.
   */
  readonly ended?: 'taken' | Refused;
}

export type Answer<T> = { readonly state: 'done'; readonly value: T } | Refused | Uncertain;

/** A command that was sent and has no known result. */
export interface Sent<Input> extends Kept<Input> {
  /** Missing while the first request is on its way. */
  readonly question?: Uncertain;
}

/** A definition, whether or not its value exists only once. */
export type AnyCommand<Input, T> = CommandSpec<Input, T, true | undefined>;

interface Place<Input, T> {
  readonly spec: AnyCommand<Input, T>;
  readonly client: CmaWebClient;
  readonly target: string;
  /** Aborts when the account that gave the command is no longer the current one. */
  readonly signal: AbortSignal;
  /** The billing state of the page, if billing is on. */
  readonly billing: object | undefined;
}

/** The clocks of the browser and the server can differ by this much. */
const CLOCK_DIFFERENCE_MS = 60_000;
/** `RETENTION` in `rest/idempotency.rs`. Later, the server takes the same key for a new command. */
const KEY_LIFETIME_MS = 24 * 60 * 60_000;
const NOTHING_CHANGED =
  'CMA did not accept this, and nothing changed. Review your choices and try again.';
const FIELD_REFUSED = 'CMA did not accept this value. Change it and try again.';
const KEY_TAKEN = 'CMA can no longer tell what became of this request';
const SAFE_REPEAT = 'Trying again repeats the same request, so this cannot happen twice.';

/** A button that waits always has a visible sentence that names the time. */
function withTime(text: string, retryAt: number | undefined, safe?: Uncertain['safe']): string {
  if (retryAt === undefined) return text;
  const time = safe === 'check' ? recheckSentence(retryAt) : retrySentence(retryAt);
  return text.includes(time) ? text : `${text} ${time}`;
}

function reason(
  error: unknown,
  refusals: Readonly<Record<string, string>>,
  retryAt: number | undefined,
): string | undefined {
  if (!(error instanceof CmaError) || error instanceof SandboxFundingError) return undefined;
  // An error from before the request has a name in place of a code.
  const code = error instanceof ApiError ? (error.code ?? '') : error.name;
  const own = Object.hasOwn(refusals, code) ? refusals[code] : undefined;
  if (own !== undefined || !(error instanceof ApiError)) return own;
  return limitMessage(error, retryAt) ?? statusSentence(error.status, retryAt);
}

/** Sends the command, or sends it again with its key, and says what the answer proves. */
export async function send<Input, T>(
  place: Place<Input, T>,
  sent: Sent<Input>,
): Promise<{ readonly answer: Answer<T>; readonly error?: unknown }> {
  const { spec, client, target, signal } = place;
  const repeated = sent.question !== undefined;
  if (repeated && forgotten(spec, sent)) return { answer: await lookUp(place, sent) };
  let error: unknown;
  try {
    const value = await spec.send(client, target, sent.input, { key: sent.key, signal });
    return { answer: { state: 'done', value } };
  } catch (caught) {
    error = caught;
  }

  // The client adds a delay of its own to a funding refusal. The server states none.
  const funding = error instanceof SandboxFundingError ? error : undefined;
  const retryAt = funding ? undefined : retryDeadline(serverDelay(error));
  const why = reason(error, spec.refusals, retryAt);
  const billing = (text: string): Billing | undefined =>
    funding && { scope: place.billing, message: `${fundingSentence(funding.status)}${text}` };
  const code = error instanceof ApiError ? error.code : undefined;
  const field = error instanceof ApiError ? error.field : undefined;
  const refusal: Refused = {
    state: 'refused',
    code,
    field,
    details: error instanceof ApiError ? error.extensions : undefined,
    message: withTime(why ?? (field ? FIELD_REFUSED : NOTHING_CHANGED), retryAt),
    billing: billing(''),
    retryAt,
  };
  const proof = commandAnswer(error, repeated ? 'unanswered' : 'none', spec.codes);
  if (proof === 'refused') return { answer: refusal, error };
  // A repeated request can get such an error from in front of the command, which may still run.
  const isStored = !repeated && spec.keyLasts === '24 hours' && endedWithError(error, spec.codes);
  const ended = proof === 'key-taken' ? 'taken' : isStored ? refusal : undefined;
  if (ended && spec.settle.by === 'lookup')
    return { answer: await lookUp(place, sent, ended), error };

  const working = code === 'idempotency_in_flight';
  // CMA says why it refused this request. That says nothing about the first one.
  const isExplained =
    repeated && !ended && !working && error instanceof ApiError && code && error.status < 500;
  const still = ` It is still not clear whether ${spec.outcome}.`;
  const known = isExplained
    ? { known: `${why ?? 'CMA did not accept this request.'}${still}`, billing: billing(still) }
    : { known: unclear(spec, ended ? KEY_TAKEN : causeOf(error)) };
  return { answer: ask(spec, sent, { ...known, retryAt, ended, working }), error };
}

function causeOf(error: unknown): string {
  if (error instanceof ApiError) {
    if (error.code === 'idempotency_in_flight') return 'CMA is still working on this';
    // Without a code, it came from something between the browser and CMA.
    return error.code
      ? 'CMA answered with an error'
      : 'An error arrived instead of an answer from CMA';
  }
  if (error instanceof ProtocolError || error instanceof ResponseObserverError)
    return 'This page could not read the answer';
  return 'No answer arrived';
}

type Outcome = Pick<AnyCommand<never, unknown>, 'outcome' | 'settle' | 'shownIn' | 'keyLasts'>;

const unclear = ({ outcome }: Outcome, cause: string) =>
  `${cause}, so it is not clear whether ${outcome}.`;
const lookFirst = ({ shownIn }: Outcome) =>
  `Look at ${shownIn} before you start again. The result can take a few minutes to appear.`;

interface Known {
  /** What the page knows, in one sentence or two. */
  readonly known: string;
  readonly billing?: Billing;
  readonly retryAt?: number;
  readonly ended?: Uncertain['ended'];
  /** The page has just looked. */
  readonly looked?: boolean;
  /**
   * The server says that it is still working on the command, so the only button repeats the
   * request. This ends by itself, even if the server's process has died: `EXECUTION_LEASE` in
   * `rest/idempotency.rs` is two minutes, and nothing extends it. From then on `reserve_with_expiry`
   * in `store/operation.rs` answers `idempotency_recovery_required`.
   */
  readonly working?: boolean;
}

/** The only place that decides what a person can do about an open question. */
function ask(
  spec: Outcome,
  sent: Sent<unknown>,
  { known, billing, retryAt, ended, looked = false, working = false }: Known,
): Uncertain {
  const canLook = spec.settle.by === 'lookup';
  const canRepeat = spec.keyLasts !== 'never' && !ended && !forgotten(spec, sent);
  // After a look, the same request can tell more. After a request, a look can.
  const repeats = canRepeat && (looked || working || !canLook);
  const safe = repeats ? 'repeat' : canLook ? 'check' : undefined;
  const restart = !safe || looked || (sent.question !== undefined && !working);
  const advice = [
    safe === 'repeat' ? SAFE_REPEAT : '',
    restart ? lookFirst(spec) : safe === 'check' ? 'Check the status before you try again.' : '',
  ];
  const time = safe && retryAt;
  const say = (text: string) => withTime([text, ...advice].filter(Boolean).join(' '), time, safe);
  return {
    state: 'uncertain',
    message: say(known),
    billing: billing && { ...billing, message: say(billing.message) },
    retryAt: time,
    safe,
    restart,
    ended,
  };
}

/** The same key would now be a new command. */
function forgotten({ keyLasts }: Outcome, { sentAt }: Kept<unknown>) {
  return keyLasts === '24 hours' && Date.now() - sentAt >= KEY_LIFETIME_MS - CLOCK_DIFFERENCE_MS;
}

/** A page that loaded again knows that the command was given, but not whether an answer came. */
export function interrupted(spec: Outcome, kept: Kept<unknown>): Uncertain {
  const known = unclear(spec, 'The page was closed before the result was known');
  return ask(spec, kept, { known });
}

/** An answer came, but the account that asked for it, or its rights, are no longer the same. */
export function unreceived(spec: Outcome, sent: Sent<unknown>): Uncertain {
  const known = unclear(spec, 'Your access changed before the answer could be shown');
  return ask(spec, sent, { known });
}

/** There is a record of a command, but it does not say which one. Only a person can look. */
export function unreadable(spec: Outcome): Uncertain {
  const known = unclear(spec, 'This browser cannot read its record of an earlier request');
  return { state: 'uncertain', message: `${known} ${lookFirst(spec)}`, restart: true };
}

/** Reads what became of the command. This never sends it. */
export async function lookUp<Input, T>(
  { spec, client, target, signal }: Place<Input, T>,
  sent: Sent<Input>,
  ended?: Uncertain['ended'],
): Promise<Answer<T>> {
  const { settle, outcome } = spec;
  if (settle.by !== 'lookup') throw new Error(`${spec.name} has no lookup.`);
  try {
    const since = sent.sentAt - CLOCK_DIFFERENCE_MS;
    const found = await settle.find(client, target, sent.input, { since, signal });
    if (found) return { state: 'done', value: found.value };
  } catch (error) {
    const known = unclear(spec, 'The status could not be read');
    const retryAt = retryDeadline(serverDelay(error));
    return ask(spec, sent, { known, retryAt, ended, looked: true });
  }
  if (ended && ended !== 'taken') return ended;
  return ask(spec, sent, { known: `There is no sign yet that ${outcome}.`, ended, looked: true });
}
