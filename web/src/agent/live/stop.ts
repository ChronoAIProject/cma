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

/** Why the server would not stop a response. Only the first request about it can tell. */
export type StopRefusal = 'inactive' | 'unsupported';

export type StopUnavailable =
  'idle' | 'checking' | 'checking-access' | 'unbound' | 'denied' | StopRefusal;

/** How a person continues a saved request. `check` never submits it. */
export type StopContinuation = 'check' | 'retry';

/**
 * What a person can ask for. `press` is the Stop button. The desktop takes over while an earlier
 * request is still on its way, or while the button leaves the next step to another one.
 */
export type StopStep = 'press' | 'takeover' | StopContinuation;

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
  /** Not accepted as far as this tab knows. Only a person continues. */
  | {
      readonly phase: 'needs_recovery';
      readonly withMessage: boolean;
      readonly action: StopContinuation;
      readonly retryAt?: number;
      /** The server has named `retryAt`, and that time has not come yet. */
      readonly waiting?: true;
    }
  /** Accepted, but it never reached the response. A new press sends a new request. */
  | { readonly phase: 'failed' };

export type StopState =
  | { readonly phase: 'unavailable'; readonly reason: StopUnavailable }
  /** `rereading`: the conversation is read again now, because a person has asked for that. */
  | (StopRequest & { readonly rereading?: true });

/** One request to stop a response, as this tab has saved it. */
export type SavedStop = {
  readonly withMessage?: boolean;
  /** The Agent's revision when it was made. A newer request never has a lower one. */
  readonly revision?: number;
} & (
  | { readonly state: 'accepted'; readonly commandId?: string }
  /** It may have reached the server, so ask before anything is sent. */
  | { readonly state: 'unanswered' }
  /** The same request may be sent again. */
  | { readonly state: 'repeatable'; readonly retryAt?: number }
);

export type StopEvent =
  /** The running response, or none. A response that ended takes its Stop with it. */
  | { readonly type: 'response'; readonly target?: StopTarget }
  /** Access and the conversation decide this, independent of any request. */
  | { readonly type: 'availability'; readonly reason?: Exclude<StopUnavailable, 'idle'> }
  /** The conversation was read again, so a refusal may be out of date. */
  | { readonly type: 'renewed' }
  | { readonly type: 'rereading'; readonly active: boolean }
  /** Time has passed. `at` is the time of day, which the server's times are compared with. */
  | { readonly type: 'time'; readonly at: number }
  | {
      readonly type: 'pressed';
      readonly target: StopTarget;
      readonly withMessage?: boolean;
      readonly takeover?: boolean;
    }
  | {
      readonly type: 'continued';
      readonly target: StopTarget;
      readonly action: StopContinuation;
      readonly withMessage?: boolean;
    }
  /** The conversation opened with these records in the tab. */
  | {
      readonly type: 'restored';
      readonly target: StopTarget;
      readonly saved?: readonly SavedStop[];
    }
  /**
   * A request or a check ended, however it ended. What is saved now is what is known.
   * `retryAt` is the time the server named, even if it refused before anything was saved.
   */
  | {
      readonly type: 'settled';
      readonly target: StopTarget;
      readonly saved?: readonly SavedStop[];
      readonly retryAt?: number;
      readonly refused?: StopRefusal;
    }
  | {
      readonly type: 'delivery';
      readonly target: StopTarget;
      readonly commandId: string;
      readonly result: 'pending' | 'delivered' | 'failed' | 'unreadable';
      readonly saved?: readonly SavedStop[];
    };

export interface Stop {
  readonly target?: StopTarget;
  readonly blocked?: Exclude<StopUnavailable, 'idle'>;
  /** This response cannot be stopped. The next one may be. */
  readonly refused?: StopRefusal;
  readonly rereading?: boolean;
  readonly request: StopRequest;
  /** Accepted commands that are known not to have reached this response, the latest last. */
  readonly undelivered: readonly string[];
}

export const STOP_OVERDUE_MS = 30_000;
/** Nothing was asked yet and nothing prevents it. */
export const readyStop: StopRequest = { phase: 'ready' };
export const noStop: Stop = { request: readyStop, undelivered: [] };

export function sameResponse(left: StopTarget | undefined, right: StopTarget | undefined) {
  return (
    left?.turn === right?.turn &&
    (left?.responseId === undefined ||
      right?.responseId === undefined ||
      left.responseId === right.responseId)
  );
}

/**
 * Which saved request is the current Stop. A response can have two: a plain Stop, and a message
 * that interrupts it.
 */
export function currentStop(
  saved: readonly SavedStop[],
  undelivered: readonly string[],
): SavedStop | undefined {
  // A plain Stop is sent only if no other request is on its way, so it replaces what was before.
  const plain = saved.find(({ state, withMessage }) => state !== 'accepted' && !withMessage);
  if (plain) return plain;
  // Two requests can have the same revision. Of those that failed, the later failure counts.
  const newestFirst = [...saved].sort(
    (left, right) =>
      (right.revision ?? 0) - (left.revision ?? 0) ||
      failure(right, undelivered) - failure(left, undelivered),
  );
  return (
    newestFirst.find((stop) => stop.state === 'accepted' && !hasFailed(stop, undelivered)) ??
    newestFirst.find(({ state }) => state !== 'accepted') ??
    newestFirst[0]
  );
}

function failure(stop: SavedStop, undelivered: readonly string[]): number {
  return stop.state === 'accepted' && stop.commandId !== undefined
    ? undelivered.indexOf(stop.commandId)
    : -1;
}

function hasFailed(stop: SavedStop, undelivered: readonly string[]): boolean {
  return failure(stop, undelivered) >= 0;
}

/**
 * Whether a person may take this step now. Every button, Escape and `LiveAgent` ask here, so that
 * what is offered is also taken. One Stop is enough, so nothing repeats one that is on its way.
 */
export function mayTakeStep(state: StopState, step: StopStep): boolean {
  if (state.phase === 'unavailable') return false;
  if (state.phase === 'needs_recovery' && state.waiting) return false;
  switch (step) {
    case 'press':
      return offersPress(state);
    // It sends no Stop.
    case 'check':
      return true;
    case 'retry':
    case 'takeover':
      return state.phase !== 'stopping' || repeatable(state);
  }
}

/** Whether the Stop button is the next step, now or once the time that the server named is over. */
function offersPress(request: StopRequest): boolean {
  return request.phase === 'ready' || request.phase === 'failed' || repeatable(request);
}

/** A message still has to be sent, and a request about another response is not held by this one. */
export function mayRequestStop(
  stop: Stop,
  event: Extract<StopEvent, { type: 'pressed' | 'continued' }>,
): boolean {
  if (event.withMessage || !sameResponse(stop.target, event.target)) return true;
  const press = event.type === 'pressed' && event.takeover ? 'takeover' : 'press';
  return mayTakeStep(stopState(stop), event.type === 'continued' ? event.action : press);
}

/** `now` comes from one steady clock. It measures how long an accepted Stop has waited. */
export function changeStop(stop: Stop, event: StopEvent, now: number): Stop {
  switch (event.type) {
    case 'response':
      if (!sameResponse(stop.target, event.target))
        return { ...stop, ...noStop, target: event.target, refused: undefined };
      return event.target?.responseId === undefined ||
        stop.target?.responseId === event.target.responseId
        ? stop
        : { ...stop, target: event.target };
    case 'availability':
      return stop.blocked === event.reason ? stop : { ...stop, blocked: event.reason };
    case 'renewed':
      return stop.refused ? { ...stop, refused: undefined } : stop;
    case 'rereading':
      return (stop.rereading ?? false) === event.active
        ? stop
        : { ...stop, rereading: event.active };
    case 'time':
      if (stop.request.phase === 'needs_recovery')
        return stop.request.waiting && (stop.request.retryAt ?? 0) <= event.at
          ? withRequest(stop, { ...stop.request, waiting: undefined })
          : stop;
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
      // A message can follow a Stop that is on its way. That Stop stays the current one.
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
        : known(stop, event.saved, now, waitsUntil(request));
    case 'settled': {
      const { refused } = event;
      return known(refused ? { ...stop, refused } : stop, event.saved, now, event.retryAt);
    }
    case 'delivery': {
      const current = request.phase === 'stopping' && request.commandId === event.commandId;
      if (event.result !== 'failed')
        return current ? withRequest(stop, { ...request, delivery: event.result }) : stop;
      if (stop.undelivered.includes(event.commandId)) return stop;
      const failed = { ...stop, undelivered: [...stop.undelivered, event.commandId] };
      return current
        ? known({ ...failed, request: notDelivered(request) }, event.saved, now)
        : failed;
    }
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
function known(stop: Stop, saved: readonly SavedStop[] = [], now: number, retryAt?: number): Stop {
  const { request, undelivered } = stop;
  const current = currentStop(saved, undelivered);
  const failed = current !== undefined && hasFailed(current, undelivered);
  const accepted = current?.state === 'accepted' && !failed ? current : undefined;
  if (request.phase === 'stopping') {
    const { commandId } = request;
    // Only another accepted request can replace one that the tab no longer has.
    if (!accepted || saved.some((one) => one.state === 'accepted' && one.commandId === commandId))
      return stop;
  }
  if (accepted)
    return withRequest(stop, {
      phase: 'stopping',
      withMessage: accepted.withMessage === true,
      commandId: accepted.commandId,
      since: now,
      overdue: false,
      delivery: 'pending',
    });
  const waitUntil = latest(current?.state === 'repeatable' ? current.retryAt : undefined, retryAt);
  if (waitUntil !== undefined || (current && !failed))
    return withRequest(stop, {
      phase: 'needs_recovery',
      withMessage: !failed && current?.withMessage === true,
      action: current?.state === 'unanswered' ? 'check' : 'retry',
      retryAt: waitUntil,
      // The clock ends this, also at once.
      waiting: waitUntil === undefined ? undefined : true,
    });
  if (current) return withRequest(stop, notDelivered(current));
  return request.phase === 'failed' ? stop : withRequest(stop, readyStop);
}

/** A message has its own notice, so the response can be stopped as before. */
function notDelivered({ withMessage }: { readonly withMessage?: boolean }): StopRequest {
  return withMessage ? readyStop : { phase: 'failed' };
}

/** The records do not have every time that the server has named. */
function waitsUntil(request: StopRequest): number | undefined {
  return request.phase === 'needs_recovery' && request.waiting ? request.retryAt : undefined;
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

const reread = new WeakMap<StopRequest, StopState>();

/** One object per request, for the same reason. */
function whileRereading(request: StopRequest): StopState {
  const state = reread.get(request) ?? { ...request, rereading: true };
  reread.set(request, state);
  return state;
}

/** The one Stop value every screen reads. */
export function stopState({ target, request, ...stop }: Stop): StopState {
  if (!target) return unavailable.idle;
  const blocked = stop.blocked ?? stop.refused;
  if (!blocked) return stop.rereading ? whileRereading(request) : request;
  // Without access nothing about the request may be shown or done. Other reasons only
  // prevent a new press, so a request already made stays visible.
  return blocked === 'checking-access' || blocked === 'denied' || offersPress(request)
    ? unavailable[blocked]
    : stop.rereading
      ? whileRereading(request)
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
    /** Not before `retryAt`. */
    readonly waiting?: boolean;
    /** This step is on its way, so it cannot be asked for again. */
    readonly working?: boolean;
  };
}

const reasons: Record<StopUnavailable, string | undefined> = {
  idle: undefined,
  checking: 'Checking response controls…',
  'checking-access': 'Checking Agent access…',
  inactive: 'This response is no longer active.',
  unsupported: 'This Agent’s runtime does not support stopping this response.',
  unbound: 'Stop is unavailable because this turn has no bound response.',
  denied: 'Only the owner can stop this response.',
};
const button = {
  label: 'Stop response',
  inProgress: false,
  atReply: false,
} as const;
const stopping = {
  label: 'Stopping response',
  inProgress: true,
  buttonText: 'Stopping…',
  atReply: true,
} as const;
const reload = ({ rereading }: { readonly rereading?: true }) =>
  ({ action: 'reload', label: 'Check status', working: rereading }) as const;

/** `replyConfirmed` is false while the page cannot tell whether the reply still runs. */
export function stopView(state: StopState, replyConfirmed = true): StopView {
  return { ...describe(state, replyConfirmed), enabled: mayTakeStep(state, 'press') };
}

function describe(state: StopState, replyConfirmed: boolean): Omit<StopView, 'enabled'> {
  switch (state.phase) {
    case 'unavailable':
      return { ...button, text: reasons[state.reason] };
    case 'ready':
      return button;
    case 'sending':
      return { ...stopping, text: 'Stopping…' };
    case 'stopping':
      if (state.delivery === 'unreadable')
        return {
          ...stopping,
          text: 'We couldn’t check this action. Reload the conversation to try again.',
          next: reload(state),
        };
      if (!state.overdue) return { ...stopping, text: 'Stopping…' };
      return {
        ...(repeatable(state) ? { ...button, atReply: true } : stopping),
        text: 'Interruption is not confirmed yet.',
        next: reload(state),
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
              waiting: !mayTakeStep(state, state.action),
            },
      };
    case 'failed':
      return {
        ...button,
        text: 'The Stop request could not be delivered.',
        atReply: true,
        next: reload(state),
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
