export type StopRetryPhase =
  | { readonly phase: 'waiting-to-retry'; readonly retryAt: number }
  | { readonly phase: 'retrying' }
  | {
      readonly phase: 'needs-recovery';
      readonly automaticRetryEnded: boolean;
      readonly statusOnly?: boolean;
    };

type Snapshot = { readonly key: string; readonly stage?: StopRetryPhase };

/** One session-local observation of the journaled cancellation being sent. */
export class StopRetryObservation {
  private snapshot?: Snapshot;
  private attempt?: object;
  private readonly listeners = new Set<() => void>();
  private readonly failures = new WeakSet<Error>();

  readonly read = () => this.snapshot;
  readonly subscribe = (listener: () => void) => {
    this.listeners.add(listener);
    return () => this.listeners.delete(listener);
  };

  ownsFailure(error: unknown): boolean {
    return error instanceof Error && this.failures.has(error);
  }

  begin(key: string) {
    const attempt = {};
    this.attempt = attempt;
    if (this.snapshot !== undefined) this.publish({ key });
    return (stage?: StopRetryPhase, failure?: unknown) => {
      // Late failures still belong to the old action, even after its stage was replaced.
      if (failure instanceof Error) this.failures.add(failure);
      if (this.attempt !== attempt || (!stage && this.snapshot === undefined)) return;
      this.publish({ key, stage });
    };
  }

  private publish(snapshot: Snapshot) {
    this.snapshot = snapshot;
    for (const listener of this.listeners) listener();
  }
}
