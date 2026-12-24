import { ApiError, CmaError, SandboxFundingError, serverDelay } from '@cma/client';
import type { CmaWebClient } from '../../api/client';
import { commandAnswer, endedWithError } from '../../vocabulary/commandAnswer';
import { statusSentence } from '../../vocabulary/errors';
import {
  limitMessage,
  recheckSentence,
  retryDeadline,
  retrySentence,
} from '../../vocabulary/limits';
import type { CommandSpec, Kept } from './spec';

/** Nothing happened, and nothing will. */
export interface Refused {
  readonly state: 'refused';
  readonly code?: string;
  /** The part of the input that the server did not accept, in the words of the server. */
  readonly field?: string;
  /** What else the server said, for example which accounts are missing. Decode it before use. */
  readonly details?: Readonly<Record<string, unknown>>;
  readonly message: string;
  /** When the server accepts another attempt, if it said so. */
  readonly retryAt?: number;
}

/** It may have happened. */
export interface Uncertain {
  readonly state: 'uncertain';
  readonly message: string;
  readonly retryAt?: number;
  /** `check` only looks. `repeat` sends the same request with the same key. */
  readonly next?: 'check' | 'repeat';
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
}

/** The clocks of the browser and the server can differ by this much. */
const CLOCK_DIFFERENCE_MS = 60_000;
const NOTHING_CHANGED =
  'CMA did not accept this, and nothing changed. Review your choices and try again.';
const FIELD_REFUSED = 'CMA did not accept this value. Change it and try again.';
const SAFE_REPEAT = 'Trying again repeats the same request, so this cannot happen twice.';

/** The text for an account that may not start paid work, with the status that the server uses. */
export function fundingSentence(status: number): string {
  return status === 402
    ? 'Your account is restricted. Recheck billing status before trying again.'
    : 'Billing status is temporarily unavailable. Try again shortly.';
}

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
  if (error instanceof SandboxFundingError) return fundingSentence(error.status);
  if (!(error instanceof CmaError)) return undefined;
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
  let error: unknown;
  try {
    const value = await spec.send(client, target, sent.input, { key: sent.key, signal });
    return { answer: { state: 'done', value } };
  } catch (caught) {
    error = caught;
  }

  // The client adds a delay of its own to a funding refusal. The server states none.
  const retryAt =
    error instanceof SandboxFundingError ? undefined : retryDeadline(serverDelay(error));
  const why = reason(error, spec.refusals, retryAt);
  const code = error instanceof ApiError ? error.code : undefined;
  const field = error instanceof ApiError ? error.field : undefined;
  const refusal: Refused = {
    state: 'refused',
    code,
    field,
    details: error instanceof ApiError ? error.extensions : undefined,
    message: withTime(why ?? (field ? FIELD_REFUSED : NOTHING_CHANGED), retryAt),
    retryAt,
  };
  const proof = commandAnswer(error, repeated ? 'unanswered' : 'none');
  if (proof === 'refused') return { answer: refusal, error };
  const next = spec.settle.by === 'lookup' ? 'check' : 'repeat';
  const taken = proof === 'key-taken';
  if (taken || (spec.keepsErrors && endedWithError(error))) {
    const otherwise = taken ? unsettled(spec) : refusal;
    if (next === 'check') return { answer: await lookUp(place, sent, otherwise), error };
    if (taken) return { answer: otherwise, error };
  }

  // This request was refused before the server looked for the first one, which may have succeeded.
  if (repeated && commandAnswer(error, 'none') === 'refused') {
    const text = `${why ?? 'This request was refused.'} It is still not clear whether ${spec.outcome}. ${SAFE_REPEAT}`;
    const message = withTime(text, retryAt, 'repeat');
    return { answer: { state: 'uncertain', message, retryAt, next: 'repeat' }, error };
  }
  const cause =
    code === 'idempotency_in_flight'
      ? 'CMA is still working on this'
      : code
        ? 'CMA answered with an error'
        : 'No answer arrived';
  const advice = next === 'check' ? 'Check the status before you try again.' : SAFE_REPEAT;
  const text = `${cause}, so it is not clear whether ${spec.outcome}. ${advice}`;
  const message = withTime(text, retryAt, next);
  return { answer: { state: 'uncertain', message, retryAt, next }, error };
}

type Outcome = Pick<CommandSpec<never, unknown>, 'outcome' | 'settle'>;

/** A page that loaded again knows that the command was given, but not whether an answer came. */
export function interrupted({ outcome, settle }: Outcome): Uncertain {
  const lookup = settle.by === 'lookup';
  const advice = lookup ? 'Check the status before you try again.' : SAFE_REPEAT;
  const message = `The page was closed before an answer arrived, so it is not clear whether ${outcome}. ${advice}`;
  return { state: 'uncertain', message, next: lookup ? 'check' : 'repeat' };
}

/** The key cannot tell anything more. A new page forgets the command, but not what it did. */
function unsettled({ outcome, settle }: Outcome): Uncertain {
  const message = `It is not clear whether ${outcome}, and repeating the request cannot tell. To start again, look whether it happened, then reload the page.`;
  return { state: 'uncertain', message, next: settle.by === 'lookup' ? 'check' : undefined };
}

/** Reads what became of the command. This never sends it. */
export async function lookUp<Input, T>(
  { spec, client, target, signal }: Place<Input, T>,
  { input, sentAt }: Sent<Input>,
  otherwise?: Refused | Uncertain,
): Promise<Answer<T>> {
  const { settle, outcome } = spec;
  if (settle.by !== 'lookup') throw new Error(`${spec.name} has no lookup.`);
  try {
    const since = sentAt - CLOCK_DIFFERENCE_MS;
    const value = await settle.find(client, target, input, { since, signal });
    if (value !== undefined) return { state: 'done', value };
  } catch (error) {
    const retryAt = retryDeadline(serverDelay(error));
    const text = `The status could not be read, so it is not clear whether ${outcome}.`;
    const message = withTime(text, retryAt, 'check');
    return { state: 'uncertain', message, retryAt, next: 'check', otherwise };
  }
  if (otherwise) return otherwise.state === 'refused' ? otherwise : { ...otherwise, otherwise };
  // The first request can still arrive. The same key makes both of them one command.
  const message = `There is no sign yet that ${outcome}. ${SAFE_REPEAT}`;
  return { state: 'uncertain', message, next: 'repeat' };
}
