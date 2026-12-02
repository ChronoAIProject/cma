import { useLayoutEffect, useMemo, useRef, useState } from 'react';
import { ApiError } from '@cma/client';
import type { CommandOptions } from '../api/client';
import { useCommand } from '../data/command';
import { useResourceAuthority } from '../data/resourceQuery';

export interface PublisherFailure {
  readonly message: string;
  readonly field?: string;
  readonly uncertain: boolean;
  readonly conflict: boolean;
}
export function publisherFailure(error: unknown): PublisherFailure {
  if (!(error instanceof ApiError))
    return {
      message: 'The outcome could not be confirmed. Retry the original request.',
      uncertain: true,
      conflict: false,
    };
  const conflict = error.code === 'trigger_draft_changed';
  const uncertain =
    error.status >= 500 ||
    error.status === 408 ||
    error.code === 'idempotency_in_flight' ||
    error.code === 'idempotency_recovery_required';
  const messages: Readonly<Record<string, string>> = {
    trigger_draft_changed: 'The saved draft changed. Your changes are still here.',
    trigger_reference_not_public:
      'Every referenced profile must be public before this Trigger can be published.',
    trigger_reference_unavailable:
      'This profile revision is no longer available. Choose another revision.',
    forbidden: 'You do not have permission to publish Triggers.',
    trigger_retired: 'This Trigger is retired.',
  };
  return {
    message:
      messages[error.code ?? ''] ??
      (uncertain
        ? 'The outcome could not be confirmed. Retry the original request.'
        : error.message),
    field: error.field,
    uncertain,
    conflict,
  };
}

type PublisherOperation<Result> = (options: CommandOptions) => Promise<Result>;

/** The retained closure pins both the original payload and every key in a multi-step command. */
export function usePublisherCommand<Result>(
  onSuccess: (result: Result) => void,
  onFailure?: (failure: PublisherFailure) => void,
) {
  const { subject, epoch, enabled } = useResourceAuthority();
  const scope = useMemo(() => ({ subject, epoch }), [subject, epoch]);
  const committed = useRef<typeof scope | undefined>(undefined);
  const retained = useRef<{ operation: PublisherOperation<Result>; key: string } | undefined>(
    undefined,
  );
  const active = useRef(false);
  const [state, setState] = useState<{
    scope: typeof scope;
    pending: boolean;
    failure?: PublisherFailure;
  }>();
  const command = useCommand<PublisherOperation<Result>, Result>({
    send: (operation, context) => operation(context),
  });

  useLayoutEffect(() => {
    committed.current = scope;
    return () => {
      committed.current = undefined;
      retained.current = undefined;
      active.current = false;
    };
  }, [scope]);

  const submit = async (operation: PublisherOperation<Result>) => {
    if (!enabled || active.current || committed.current !== scope) return;
    const intent = (retained.current ??= { operation, key: crypto.randomUUID() });
    active.current = true;
    setState({ scope, pending: true });
    let result: Result;
    try {
      result = await command.run(intent.operation, intent.key);
    } catch (error) {
      if (committed.current !== scope) return;
      // A same-owner authority pause can interrupt an accepted write. Retain
      // the original intent until its outcome is confirmed or rejected.
      const failure = publisherFailure(error);
      if (!failure.uncertain) retained.current = undefined;
      active.current = false;
      setState({ scope, pending: false, failure });
      onFailure?.(failure);
      return;
    }
    if (committed.current !== scope) return;
    retained.current = undefined;
    active.current = false;
    setState({ scope, pending: false });
    onSuccess(result);
  };
  const current = state?.scope === scope ? state : undefined;
  const pending = current?.pending ?? false;
  const failure = current?.failure;
  return {
    pending,
    failure,
    locked: !enabled || pending || failure?.uncertain === true,
    submit,
    clearFailure: () => setState({ scope, pending }),
    retry: () => {
      if (retained.current !== undefined) void submit(retained.current.operation);
    },
  };
}
