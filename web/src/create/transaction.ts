import { useFundingDispatchGuard } from '../data/useFundingDispatchGuard';
import { fundingActionMessage } from '../data/fundingActionMessage';
import { SandboxFundingError } from '@cma/client';
import { SandboxFundingContext } from '../data/sandboxStanding';
import { useContext, useLayoutEffect, useRef, useState } from 'react';
import { CommandKeys, type CommandOptions } from '../api/client';
import { useRetryCooldown } from '../ui/useRetryCooldown';
import { creationFailure, type CreationFailure } from './failure';

type CreationOperation<Result> = (options: CommandOptions, retrying: boolean) => Promise<Result>;

/** The retained closure owns both the immutable body and the command key. */
export function useCreationCommand<Result>(
  onCreated: (result: Result) => void,
  recovery?: {
    readonly restored?: { readonly key: string; readonly operation: CreationOperation<Result> };
    readonly settle: (key: string) => void;
  },
) {
  const restored = recovery?.restored;
  const funding = useContext(SandboxFundingContext);
  const canSpend = useFundingDispatchGuard();
  const [pending, setPending] = useState(false);
  const [failure, setFailure] = useState<
    | undefined
    | { readonly kind: 'ordinary'; readonly failure: CreationFailure }
    | {
        readonly kind: 'funding';
        readonly failure: CreationFailure;
        readonly status: number;
        readonly scope: object | undefined;
      }
  >(() =>
    restored
      ? { kind: 'ordinary', failure: creationFailure(new Error('Unconfirmed creation'), true) }
      : undefined,
  );
  const waiting = useRetryCooldown(failure?.failure.retryAt);
  const active = useRef<AbortController | undefined>(undefined);
  const retained = useRef(restored?.operation);
  const restoredKey = useRef(restored?.key);
  const unresolved = useRef(restored !== undefined);
  const keys = useRef(new CommandKeys());
  useLayoutEffect(() => () => active.current?.abort(), []);
  const submit = async (operation: NonNullable<typeof retained.current>) => {
    if (active.current !== undefined || (!unresolved.current && !canSpend())) return;
    retained.current ??= operation;
    const request = new AbortController();
    const key = restoredKey.current ?? keys.current.for('create');
    active.current = request;
    setPending(true);
    setFailure(undefined);
    try {
      const result = await retained.current(
        {
          idempotencyKey: key,
          signal: request.signal,
        },
        unresolved.current,
      );
      if (request.signal.aborted) return;
      recovery?.settle(key);
      keys.current.settle('create');
      restoredKey.current = undefined;
      retained.current = undefined;
      unresolved.current = false;
      onCreated(result);
    } catch (error: unknown) {
      if (request.signal.aborted) return;
      funding?.reportRefusal(error);
      const definitive = error instanceof SandboxFundingError && !unresolved.current;
      const failure = creationFailure(error, unresolved.current);
      const problem = definitive ? { ...failure, uncertain: false } : failure;
      unresolved.current = problem.uncertain;
      setFailure(
        definitive
          ? { kind: 'funding', failure: problem, status: error.status, scope: funding?.scope }
          : { kind: 'ordinary', failure: problem },
      );
      if (!problem.uncertain) {
        recovery?.settle(key);
        retained.current = undefined;
        restoredKey.current = undefined;
        keys.current.settle('create');
      }
    } finally {
      active.current = undefined;
      if (!request.signal.aborted) setPending(false);
    }
  };
  return {
    pending,
    failure:
      failure?.kind === 'funding'
        ? {
            ...failure.failure,
            message:
              fundingActionMessage(
                {
                  kind: 'sandbox-funding-refusal',
                  status: failure.status,
                  action: 'create',
                  scope: failure.scope,
                },
                funding?.enabled ? funding.scope : undefined,
              ) ?? failure.failure.message,
          }
        : failure?.failure,
    /** The server stated when it accepts another attempt, and that time has not come. */
    waiting,
    locked: pending || failure?.failure.uncertain === true,
    submit,
    retry: () => {
      if (retained.current !== undefined) void submit(retained.current);
    },
  };
}
