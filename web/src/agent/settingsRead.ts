import type { ReadResult } from '../data/readScheduler';
import { settingsFailure, type SettingsFailure } from './settingsFailure';
import { retrySchedule } from './transport/readRetry';

export type SettingsSample<View> =
  { kind: 'snapshot'; view: View } | { kind: 'failure'; failure: SettingsFailure; retryAt: number };

export function createSettingsRead<View>() {
  let failures = 0;
  let floor = 0;
  let nextHint = 0;
  let explicit = false;
  let denied: SettingsFailure | undefined;
  return {
    requestRetry: () => {
      explicit = true;
    },
    observePendingWrite: () => {
      nextHint = 0;
    },
    async read(
      signal: AbortSignal,
      load: (signal: AbortSignal) => Promise<View>,
      pending: (view: View) => boolean,
      notBefore: number,
    ): Promise<ReadResult<SettingsSample<View> | undefined>> {
      if (denied && !explicit)
        return { value: { kind: 'failure', failure: denied, retryAt: floor } };
      const due = Math.max(floor, notBefore, explicit ? 0 : nextHint);
      if (due > Date.now())
        return { value: undefined, recovery: { kind: 'pending', nextAt: due, retryAt: due } };
      explicit = false;
      try {
        const view = await load(signal);
        signal.throwIfAborted();
        denied = undefined;
        failures = 0;
        floor = 0;
        const value = { kind: 'snapshot', view } as const;
        const changing = pending(view);
        nextHint = Date.now() + (changing ? 2000 : 1000);
        return changing
          ? { value, recovery: { kind: 'pending', nextAt: nextHint, hintAt: nextHint } }
          : { value };
      } catch (cause) {
        signal.throwIfAborted();
        const failure = settingsFailure(cause, true);
        const delay =
          failure.kind === 'denied' ? failure.retryAfterMs : retrySchedule(cause, ++failures).next;
        floor = Date.now() + delay;
        if (failure.kind === 'denied') denied = failure;
        const value = {
          kind: 'failure',
          failure: denied ?? failure,
          retryAt: floor,
        } as const;
        return denied
          ? { value }
          : { value, recovery: { kind: 'pending', nextAt: floor, retryAt: floor } };
      }
    },
  };
}
