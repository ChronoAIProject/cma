import { useLayoutEffect, useMemo, useRef, useState } from 'react';
import { ApiError } from '@cma/client';
import { useCommand } from '../data/command';
import { useResourceAuthority } from '../data/resourceQuery';
import {
  createPublisherIntents,
  type PublisherFailure,
  type PublisherIntent,
  type PublisherIntents,
  type PublisherOperation,
} from '../state/publisherCommands';

const interrupted: PublisherFailure = {
  message: 'The outcome could not be confirmed. Retry the original request.',
  uncertain: true,
  conflict: false,
};

export function publisherFailure(error: unknown): PublisherFailure {
  if (!(error instanceof ApiError)) return interrupted;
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
    message: messages[error.code ?? ''] ?? (uncertain ? interrupted.message : error.message),
    field: error.field,
    uncertain,
    conflict,
  };
}

/** The retained closure pins both the original payload and every key in a multi-step command. */
export function usePublisherCommand<Result, Progress = never>(
  onSuccess: (result: Result) => void,
  onFailure?: (failure: PublisherFailure) => void,
  retention?: {
    readonly intents?: PublisherIntents<Result, Progress>;
    readonly key: string;
    readonly owner: string;
    readonly onProgress: (progress: Progress) => void;
  },
) {
  const { subject, epoch, enabled, session } = useResourceAuthority();
  const localIntents = useMemo(() => createPublisherIntents<Result, Progress>(subject), [subject]);
  const owner = subject ?? retention?.owner;
  const retained = retention?.intents;
  const allowed = enabled && (retention === undefined || owner === retention.owner);
  const intents = retained?.owner === owner && retained ? retained : localIntents;
  const key = retention?.key ?? '';
  const scope = useMemo(
    () => ({ subject, epoch, session, allowed, intents, key }),
    [subject, epoch, session, allowed, intents, key],
  );
  const committed = useRef<typeof scope | undefined>(undefined);
  const [rejected, setRejected] = useState<{ scope: typeof scope; failure: PublisherFailure }>();
  const saved = intents.useIntent(key);
  const isCurrent = () => committed.current === scope && !session?.aborted;
  const command = useCommand<PublisherOperation<Result, Progress>, Result>({
    send: (operation, context) =>
      operation(context, (progress) => {
        if (isCurrent() && !context.signal.aborted) retention?.onProgress(progress);
      }),
  });

  useLayoutEffect(() => {
    committed.current = scope;
    return () => {
      committed.current = undefined;
    };
  }, [scope]);

  const run = async (intent: PublisherIntent<Result, Progress>) => {
    intents.write(key, intent);
    setRejected(undefined);
    let result: Result;
    try {
      result = await command.run(intent.operation, intent.key);
    } catch (error) {
      if (!isCurrent()) return;
      const failure = publisherFailure(error);
      intents.write(key, failure.uncertain ? { ...intent, failure } : undefined);
      if (!failure.uncertain) setRejected({ scope, failure });
      onFailure?.(failure);
      return;
    }
    if (!isCurrent()) return;
    intents.write(key, undefined);
    onSuccess(result);
  };
  // An earlier view or authorization may have sent the request before it was
  // cancelled. Its owner must explicitly retry the original operation.
  const pending = saved?.attempt === scope && saved.failure === undefined;
  const failure =
    saved === undefined
      ? rejected?.scope === scope
        ? rejected.failure
        : undefined
      : (saved.failure ?? (pending ? undefined : interrupted));
  const canRun = () => allowed && isCurrent();
  return {
    pending,
    failure,
    hasIntent: saved !== undefined,
    locked: !allowed || saved !== undefined,
    submit: async (operation: PublisherOperation<Result, Progress>) => {
      if (!canRun() || intents.read(key)) return;
      await run({ operation, key: crypto.randomUUID(), attempt: scope });
    },
    clearFailure: () => {
      if (canRun() && intents.read(key) === undefined) setRejected(undefined);
    },
    retry: () => {
      const intent = intents.read(key);
      if (canRun() && intent && (intent.attempt !== scope || intent.failure !== undefined))
        void run({ operation: intent.operation, key: intent.key, attempt: scope });
    },
  };
}
