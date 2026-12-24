/**
 * Stop for one response, from the press until the response has ended.
 *
 * Every change is an event below, and every event names the response it is about. An event
 * about another response changes nothing. No other file keeps Stop state.
 */

/** The older protocol names a response by its turn only. */
export interface StopTarget {
  readonly turn: string;
  readonly responseId?: string;
}

export type StopUnavailable =
  | 'idle'
  | 'checking'
  | 'checking-access'
  | 'check-failed'
  | 'inactive'
  | 'unsupported'
  | 'unbound'
  | 'denied';

/** How a person continues a saved request. `check` never submits it. */
export type StopContinuation = 'check' | 'retry';

/** `withMessage`: the message that interrupts the response carries the Stop. */
export type StopRequest =
  | { readonly phase: 'ready' }
  /** On its way to the server. Automatic attempts belong to the same press. */
  | { readonly phase: 'sending'; readonly withMessage: boolean }
  /** The server has it. The response ends later, through its own events. */
  | {
      readonly phase: 'stopping';
      readonly withMessage: boolean;
      readonly commandId?: string;
      readonly since: number;
      readonly overdue: boolean;
      readonly delivery: 'pending' | 'delivered' | 'unreadable';
    }
  /** Asking what became of a saved request. This never submits it. */
  | { readonly phase: 'checking' }
  /** "Try stopping again" is on its way. */
  | { readonly phase: 'retrying' }
  /** Not accepted as far as this tab knows. Only a person continues, not before `retryAt`. */
  | {
      readonly phase: 'needs_recovery';
      readonly withMessage: boolean;
      readonly action: StopContinuation;
      readonly retryAt?: number;
    }
  /** Accepted, but it never reached the response. A new press sends a new request. */
  | { readonly phase: 'failed' };

export type StopState =
  { readonly phase: 'unavailable'; readonly reason: StopUnavailable } | StopRequest;

/** What this tab has saved about the request for one response. */
export type SavedStop = { readonly withMessage?: boolean } & (
  | { readonly state: 'accepted'; readonly commandId?: string }
  /** It may have reached the server, so ask before anything is sent. */
  | { readonly state: 'unanswered' }
  /** The same request may be sent again. */
  | { readonly state: 'repeatable'; readonly retryAt?: number }
);

export type StopEvent =
  /** The running response, or none. A response that ended takes its Stop with it. */
  | { readonly type: 'response'; readonly target?: StopTarget }
  /** Access, ownership and the runtime decide this, independent of any request. */
  | { readonly type: 'availability'; readonly reason?: Exclude<StopUnavailable, 'idle'> }
  | { readonly type: 'time' }
  | { readonly type: 'pressed'; readonly target: StopTarget; readonly withMessage?: boolean }
  | {
      readonly type: 'continued';
      readonly target: StopTarget;
      readonly action: StopContinuation;
    }
  /** The conversation opened with this record in the tab. */
  | { readonly type: 'restored'; readonly target: StopTarget; readonly saved?: SavedStop }
  /**
   * A request or a check ended, however it ended. What is saved now is what is known.
   * `retryAt` is the time the server named, even if it refused before anything was saved.
   */
  | {
      readonly type: 'settled';
      readonly target: StopTarget;
      readonly saved?: SavedStop;
      readonly retryAt?: number;
    }
  | {
      readonly type: 'delivery';
      readonly target: StopTarget;
      readonly commandId: string;
      readonly result: 'pending' | 'delivered' | 'failed' | 'unreadable';
    };

export interface Stop {
  readonly target?: StopTarget;
  readonly blocked?: Exclude<StopUnavailable, 'idle'>;
  readonly request: StopRequest;
  /** The accepted command that is known not to have reached this response. */
  readonly undelivered?: string;
}

export const STOP_OVERDUE_MS = 30_000;
/** Nothing was asked yet and nothing prevents it. */
export const readyStop: StopRequest = { phase: 'ready' };
export const noStop: Stop = { request: readyStop };

export function sameResponse(left: StopTarget | undefined, right: StopTarget | undefined) {
  return (
    left?.turn === right?.turn &&
    (left?.responseId === undefined ||
      right?.responseId === undefined ||
      left.responseId === right.responseId)
  );
}

/** `now` comes from one steady clock. It measures how long an accepted Stop has waited. */
export function changeStop(stop: Stop, event: StopEvent, now: number): Stop {
  switch (event.type) {
    case 'response':
      if (!sameResponse(stop.target, event.target))
        return { target: event.target, blocked: stop.blocked, request: readyStop };
      return event.target?.responseId === undefined ||
        stop.target?.responseId === event.target.responseId
        ? stop
        : { ...stop, target: event.target };
    case 'availability':
      return stop.blocked === event.reason ? stop : { ...stop, blocked: event.reason };
    case 'time':
      return stop.request.phase === 'stopping' &&
        !stop.request.withMessage &&
        now - stop.request.since >= STOP_OVERDUE_MS
        ? withRequest(stop, { ...stop.request, overdue: true })
        : stop;
    default:
      return stop.target && sameResponse(stop.target, event.target)
        ? changeRequest(stop, event, now)
        : stop;
  }
}

function changeRequest(
  stop: Stop,
  event: Extract<StopEvent, { target: StopTarget }>,
  now: number,
): Stop {
  const { request } = stop;
  switch (event.type) {
    case 'pressed':
      return request.phase === 'stopping' && !repeatable(request)
        ? stop
        : withRequest(stop, { phase: 'sending', withMessage: event.withMessage === true });
    case 'continued':
      return request.phase === 'needs_recovery'
        ? withRequest(stop, { phase: event.action === 'check' ? 'checking' : 'retrying' })
        : stop;
    case 'restored':
      // A request of this page reports its own end.
      return ['sending', 'checking', 'retrying'].includes(request.phase)
        ? stop
        : known(stop, event.saved, undefined, now);
    case 'settled':
      return known(stop, event.saved, event.retryAt, now);
    case 'delivery':
      if (request.phase !== 'stopping' || request.commandId !== event.commandId) return stop;
      return event.result === 'failed'
        ? { ...stop, undelivered: event.commandId, request: undelivered(request.withMessage) }
        : withRequest(stop, { ...request, delivery: event.result });
    default:
      return event satisfies never;
  }
}

/**
 * The older protocol names no command, so nobody can find out what became of its Stop. Once
 * that has taken too long, a person can ask again.
 */
function repeatable(request: StopRequest): boolean {
  return request.phase === 'stopping' && request.overdue && request.commandId === undefined;
}

/** Everything known once no request is on its way. */
function known(
  stop: Stop,
  saved: SavedStop | undefined,
  retryAt: number | undefined,
  now: number,
): Stop {
  const { request } = stop;
  const withMessage = saved?.withMessage === true;
  if (saved?.state === 'accepted') {
    const { commandId } = saved;
    if (commandId !== undefined && commandId === stop.undelivered)
      return withRequest(stop, undelivered(withMessage));
    if (request.phase === 'stopping' && request.commandId === commandId) return stop;
    return withRequest(stop, {
      phase: 'stopping',
      withMessage,
      commandId,
      since: now,
      overdue: false,
      delivery: 'pending',
    });
  }
  // A later request cannot take back an acceptance.
  if (request.phase === 'stopping') return stop;
  const waitUntil = latest(saved?.state === 'repeatable' ? saved.retryAt : undefined, retryAt);
  if (!saved && waitUntil === undefined)
    return request.phase === 'failed' ? stop : withRequest(stop, readyStop);
  return withRequest(stop, {
    phase: 'needs_recovery',
    withMessage,
    action: saved?.state === 'unanswered' ? 'check' : 'retry',
    retryAt: waitUntil,
  });
}

/** A message has its own notice, so the response can be stopped as before. */
function undelivered(withMessage: boolean): StopRequest {
  return withMessage ? readyStop : { phase: 'failed' };
}

function latest(left: number | undefined, right: number | undefined): number | undefined {
  return left === undefined || right === undefined ? (left ?? right) : Math.max(left, right);
}

function withRequest(stop: Stop, request: StopRequest): Stop {
  return sameFields(stop.request, request) ? stop : { ...stop, request };
}

function sameFields(left: object, right: object): boolean {
  const next = new Map<string, unknown>(Object.entries(right));
  return (
    next.size === Object.keys(left).length &&
    Object.entries(left).every(([name, value]) => next.has(name) && next.get(name) === value)
  );
}

const unavailable = Object.fromEntries(
  (
    [
      'idle',
      'checking',
      'checking-access',
      'check-failed',
      'inactive',
      'unsupported',
      'unbound',
      'denied',
    ] as const satisfies readonly StopUnavailable[]
  ).map((reason) => [reason, { phase: 'unavailable', reason }]),
) as Record<StopUnavailable, StopState>;

/** One object per reason, so an unchanged state keeps its identity. */
export function stopUnavailable(reason: StopUnavailable): StopState {
  return unavailable[reason];
}

/** The one Stop value every screen reads. */
export function stopState({ target, blocked, request }: Stop): StopState {
  if (!target) return unavailable.idle;
  if (!blocked) return request;
  // Without access nothing about the request may be shown or done. Other reasons only
  // prevent a new press, so a request already made stays visible.
  return blocked === 'checking-access' ||
    blocked === 'denied' ||
    request.phase === 'ready' ||
    request.phase === 'failed' ||
    repeatable(request)
    ? unavailable[blocked]
    : request;
}

/** `reload` reads the conversation again. */
export type StopAction = StopContinuation | 'reload';

/** Everything a screen says and offers about Stop. */
export interface StopView {
  readonly label: 'Stop response' | 'Stopping response';
  readonly enabled: boolean;
  readonly inProgress: boolean;
  readonly text?: string;
  /** What the button says of itself while the reply shows `text`. */
  readonly buttonText?: string;
  /** The text belongs beside the reply. The composer repeats it only if the reply cannot. */
  readonly atReply: boolean;
  /** The one step beside the text. */
  readonly next?: {
    readonly action: StopAction;
    readonly label: 'Check status' | 'Try stopping again';
    readonly retryAt?: number;
  };
}

const reasons: Record<StopUnavailable, string | undefined> = {
  idle: undefined,
  checking: 'Checking response controls…',
  'checking-access': 'Checking Agent access…',
  'check-failed': 'Could not verify Stop for this response.',
  inactive: 'This response is no longer active.',
  unsupported: 'This Agent’s runtime does not support stopping this response.',
  unbound: 'Stop is unavailable because this turn has no bound response.',
  denied: 'Only the owner can stop this response.',
};
const button = {
  label: 'Stop response',
  enabled: false,
  inProgress: false,
  atReply: false,
} as const;
const stopping = {
  label: 'Stopping response',
  enabled: false,
  inProgress: true,
  buttonText: 'Stopping…',
  atReply: true,
} as const;
const reload = { action: 'reload', label: 'Check status' } as const;

/** `replyConfirmed` is false while the page cannot tell whether the reply still runs. */
export function stopView(state: StopState, replyConfirmed = true): StopView {
  switch (state.phase) {
    case 'unavailable':
      return { ...button, text: reasons[state.reason] };
    case 'ready':
      return { ...button, enabled: true };
    case 'sending':
      return { ...stopping, text: 'Stopping…' };
    case 'stopping':
      if (state.delivery === 'unreadable')
        return {
          ...stopping,
          text: 'We couldn’t check this action. Reload the conversation to try again.',
          next: reload,
        };
      if (!state.overdue) return { ...stopping, text: 'Stopping…' };
      return {
        ...(repeatable(state) ? { ...button, enabled: true, atReply: true } : stopping),
        text: 'Interruption is not confirmed yet.',
        next: reload,
      };
    case 'checking':
    case 'retrying':
      return { ...button, text: 'Checking Stop request…' };
    case 'needs_recovery':
      return {
        ...button,
        text: replyConfirmed
          ? 'The reply is still running.'
          : 'We couldn’t confirm the reply stopped.',
        atReply: true,
        // The message's own panel continues the message together with its Stop.
        next: state.withMessage
          ? undefined
          : {
              action: state.action,
              label: state.action === 'check' ? 'Check status' : 'Try stopping again',
              retryAt: state.retryAt,
            },
      };
    case 'failed':
      return {
        ...button,
        enabled: true,
        text: 'The Stop request could not be delivered.',
        atReply: true,
        next: reload,
      };
    default:
      return state satisfies never;
  }
}

/** The wait the server asked for. The announcement does not count down. */
export function stopWaitText(action: StopAction, secondsLeft: number | undefined) {
  const again = action === 'retry' ? 'You can try stopping again' : 'You can check again';
  return secondsLeft === undefined
    ? { message: `${again} now.`, announcement: `${again} now.` }
    : {
        message: `The server is busy. ${again} in ${secondsLeft}s.`,
        announcement: `The server is busy. ${again} soon.`,
      };
}
