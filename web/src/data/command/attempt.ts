import { ApiError, CmaError, SandboxFundingError, serverDelay } from '@cma/client';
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
   * `check` only looks. `repeat` sends the same request with the same key. If neither can tell
   * any more, a person looks for the result and then decides to `restart`.
   */
  readonly next: 'check' | 'repeat' | 'restart';
  /** Another request cannot bring more. This is the answer if a lookup finds no result. */
  readonly otherwise?: Refused | Uncertain;
}

export type Answer<T> = { readonly state: 'done'; readonly value: T } | Refused | Uncertain;

/** A command that was sent and has no known result. */
export interface Sent<Input> extends Kept<Input> {
  /** Missing while the first request is on its way. */
  readonly question?: Uncertain;
}

interface Place<Input, T> {
  readonly spec: CommandSpec<Input, T>;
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
const SAFE_REPEAT = 'Trying again repeats the same request, so this cannot happen twice.';

/** A button that waits always has a visible sentence that names the time. */
function withTime(text: string, retryAt: number | undefined, next?: Uncertain['next']): string {
  if (retryAt === undefined) return text;
  const time = next === 'check' ? recheckSentence(retryAt) : retrySentence(retryAt);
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
  if (repeated && forgotten(spec, sent)) return { answer: undecided(spec, FORGOTTEN) };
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
  if (proof === 'key-taken' || (spec.keepsErrors && endedWithError(error, spec.codes))) {
    const otherwise = proof === 'key-taken' ? undecided(spec, KEY_TAKEN) : refusal;
    const looks = spec.settle.by === 'lookup';
    return { answer: looks ? await lookUp(place, sent, otherwise) : otherwise, error };
  }

  // This request was refused before the server looked for the first one, which may have succeeded.
  if (repeated && commandAnswer(error, 'none', spec.codes) === 'refused') {
    const open = ` It is still not clear whether ${spec.outcome}. ${SAFE_REPEAT}`;
    const message = withTime(`${why ?? 'This request was refused.'}${open}`, retryAt, 'repeat');
    const answer = { state: 'uncertain', message, retryAt, next: 'repeat' } as const;
    return { answer: { ...answer, billing: billing(open) }, error };
  }
  const cause =
    code === 'idempotency_in_flight'
      ? 'CMA is still working on this'
      : code
        ? 'CMA answered with an error'
        : NO_ANSWER;
  return { answer: unanswered(spec, cause, retryAt), error };
}

const NO_ANSWER = 'No answer arrived';
const KEY_TAKEN = 'CMA can no longer tell what became of this request';
const FORGOTTEN = 'CMA forgets a request after 24 hours';
const UNREADABLE = 'This browser cannot read its record of an earlier request';

type Outcome = Pick<CommandSpec<never, unknown>, 'outcome' | 'settle' | 'shownIn'>;

function unanswered({ outcome, settle }: Outcome, cause: string, retryAt?: number): Uncertain {
  const next = settle.by === 'lookup' ? 'check' : 'repeat';
  const advice = next === 'check' ? 'Check the status before you try again.' : SAFE_REPEAT;
  const text = `${cause}, so it is not clear whether ${outcome}. ${advice}`;
  return { state: 'uncertain', message: withTime(text, retryAt, next), retryAt, next };
}

/** Neither a look nor the same request can tell any more. Only a person can end this question. */
function undecided({ outcome, shownIn }: Outcome, cause: string): Uncertain {
  const message = `${cause}, so it is not clear whether ${outcome}. Look at ${shownIn} before you start again.`;
  return { state: 'uncertain', message, next: 'restart' };
}

/** The same key would now be a new command. */
function forgotten<Input, T>({ keepsErrors }: CommandSpec<Input, T>, { sentAt }: Kept<Input>) {
  return keepsErrors === true && Date.now() - sentAt >= KEY_LIFETIME_MS - CLOCK_DIFFERENCE_MS;
}

/** A page that loaded again knows that the command was given, but not whether an answer came. */
export function interrupted(spec: Outcome): Uncertain {
  return unanswered(spec, 'The page was closed before an answer arrived');
}

/** An answer came, but the account that asked for it is no longer there to receive it. */
export function unreceived(spec: Outcome): Uncertain {
  return unanswered(spec, NO_ANSWER);
}

/** There is a record of a command, but nothing can be learned from it. */
export function unreadable(spec: Outcome): Uncertain {
  return undecided(spec, UNREADABLE);
}

/** Reads what became of the command. This never sends it. */
export async function lookUp<Input, T>(
  { spec, client, target, signal }: Place<Input, T>,
  sent: Sent<Input>,
  otherwise?: Refused | Uncertain,
): Promise<Answer<T>> {
  const { settle, outcome } = spec;
  if (settle.by !== 'lookup') throw new Error(`${spec.name} has no lookup.`);
  try {
    const since = sent.sentAt - CLOCK_DIFFERENCE_MS;
    const value = await settle.find(client, target, sent.input, { since, signal });
    if (value !== undefined) return { state: 'done', value };
  } catch (error) {
    const retryAt = retryDeadline(serverDelay(error));
    const text = `The status could not be read, so it is not clear whether ${outcome}.`;
    const message = withTime(text, retryAt, 'check');
    return { state: 'uncertain', message, retryAt, next: 'check', otherwise };
  }
  if (otherwise) return otherwise;
  if (forgotten(spec, sent)) return undecided(spec, FORGOTTEN);
  // The first request can still arrive. The same key makes both of them one command.
  const message = `There is no sign yet that ${outcome}. ${SAFE_REPEAT}`;
  return { state: 'uncertain', message, next: 'repeat' };
}
