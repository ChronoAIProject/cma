export type CurrentUser = (
  signal?: AbortSignal,
  options?: {
    readonly requireLatest?: boolean;
    /** A person asked. Only a wait the server named may hold this check back. */
    readonly manual?: boolean;
    /** Nobody waits for what this check is for, so it holds up no other one. */
    readonly background?: boolean;
  },
) => Promise<string | undefined>;

interface Subscriber {
  readonly background: boolean;
  readonly resolve: (user: string | undefined) => void;
  readonly reject: (error: unknown) => void;
  readonly detach: () => void;
}

interface Batch {
  readonly request: AbortController;
  readonly subscribers: Set<Subscriber>;
  /** One of the callers acts for a person. */
  manual: boolean;
  /** All callers that are left are in the background. */
  background: boolean;
}

const counts = { requests: 0, joined: 0, handoffs: 0 };

/** Diagnostics contain counts only, never account identifiers or credentials. */
export const identityGateDiagnostics = () => ({ ...counts });

// Adjacent read-only continuations consume one recent proof. Mutations and
// publication still perform their own fresh identity checks.
export const IDENTITY_HANDOFF_ENABLED = true;
const handoffLifetimeMs = 250;

/** A single adjacent continuation, never a reusable session cache. */
export function createIdentityHandoff(enabled = IDENTITY_HANDOFF_ENABLED) {
  const provedAt = performance.now();
  let available = true;
  return () => {
    const elapsed = performance.now() - provedAt;
    const valid = available && enabled && elapsed >= 0 && elapsed <= handoffLifetimeMs;
    available = false;
    if (valid) counts.handoffs += 1;
    return valid;
  };
}

/**
 * One in-flight read and one queued batch; completed authority is never cached. A background read
 * comes on top: the next batch starts beside it, unless that one is in the background as well.
 *
 * Nobody has to wait because of a caller in the background. That caller does not start a batch that
 * others have joined either, because who asks a moment later would then miss it.
 */
export function createIdentityGate(currentUser: CurrentUser) {
  const running = new Set<Batch>();
  let queued: Batch | undefined;

  const start = (background = false) => {
    const batch = queued;
    if (batch === undefined || (background && !batch.background)) return;
    if ([...running].some(({ background }) => batch.background || !background)) return;
    queued = undefined;
    if (batch.subscribers.size === 0) return;
    running.add(batch);
    counts.requests += 1;
    const settle = (complete: (subscriber: Subscriber) => void) => {
      for (const subscriber of batch.subscribers) {
        subscriber.detach();
        complete(subscriber);
      }
      batch.subscribers.clear();
      running.delete(batch);
      // Start only after queued callers have registered. No caller can join a
      // request that began before its own check, even when results resolve fast.
      startNext();
    };
    try {
      void currentUser(batch.request.signal, { manual: batch.manual }).then(
        (user) => settle((subscriber) => subscriber.resolve(user)),
        (error: unknown) => settle((subscriber) => subscriber.reject(error)),
      );
    } catch (error) {
      settle((subscriber) => subscriber.reject(error));
    }
  };

  const startNext = () => {
    const background = queued?.background;
    queueMicrotask(() => start(background));
  };

  return {
    check(
      signal?: AbortSignal,
      { manual = false, background = false }: Parameters<CurrentUser>[1] = {},
    ): Promise<string | undefined> {
      if (signal?.aborted) return Promise.reject(signal.reason);
      if (queued === undefined)
        queued = { request: new AbortController(), subscribers: new Set(), manual, background };
      else counts.joined += 1;
      const batch = queued;
      batch.manual ||= manual;
      batch.background &&= background;
      const result = new Promise<string | undefined>((resolve, reject) => {
        const subscriber: Subscriber = {
          background,
          resolve,
          reject,
          detach: () => signal?.removeEventListener('abort', abort),
        };
        const abort = () => {
          subscriber.detach();
          batch.subscribers.delete(subscriber);
          reject(signal?.reason);
          if (batch.subscribers.size === 0) {
            batch.request.abort();
            if (queued === batch) queued = undefined;
          } else if ([...batch.subscribers].every((left) => left.background)) {
            batch.background = true;
            startNext();
          }
        };
        batch.subscribers.add(subscriber);
        signal?.addEventListener('abort', abort, { once: true });
      });
      queueMicrotask(() => start(background));
      return result;
    },
  };
}
