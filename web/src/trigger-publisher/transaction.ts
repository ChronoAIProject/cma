import { useLayoutEffect, useMemo, useRef, useState } from 'react';
import { ApiError } from '@cma/client';
import { CreateAccountError } from '../auth/createAccount';
import { useSessionMutation } from '../data/command';
import { useResourceAuthority } from '../data/resourceQuery';
import { DesktopSelectionMismatch } from './saveDraft';
import {
  createPublisherIntents,
  type PublisherFailure,
  type PublisherIntent,
  type PublisherIntents,
  type PublisherOperation,
  type PublisherRequest,
} from '../state/publisherCommands';

const interrupted: PublisherFailure = {
  message: 'The outcome could not be confirmed. Retry the original request.',
  uncertain: true,
  conflict: false,
};

const recoveryUnavailable: PublisherFailure = {
  message:
    'Could not save this request for recovery. Check that tab storage is available and try again.',
  uncertain: false,
  conflict: false,
};

export function publisherFailure(error: unknown): PublisherFailure {
  if (error instanceof CreateAccountError) return { ...interrupted, message: error.message };
  if (error instanceof DesktopSelectionMismatch)
    return {
      message: error.message,
      uncertain: error.publication,
      conflict: false,
      field: error.publication ? undefined : 'target.inline.machine_included',
    };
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
    machine_image_conflict: 'A shared desktop cannot use a fixed image.',
    trigger_machine_unavailable:
      'A shared desktop is unavailable. Try again later or clear the shared desktop option.',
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
    readonly restored?: PublisherRequest<Result, Progress>;
    readonly onSettled?: (key: string) => void;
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
  const restored = retention?.restored;
  const isCurrent = () => committed.current === scope && !session?.aborted;
  const command = useSessionMutation<PublisherOperation<Result, Progress>, Result>({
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

  const settle = (
    intent: PublisherIntent<Result, Progress>,
    outcome: { result: Result } | { failure: PublisherFailure },
  ) => {
    try {
      intent.settle?.(outcome);
      intents.write(key, undefined);
      retention?.onSettled?.(intent.key);
      return true;
    } catch {
      console.warn('Could not clear Trigger command recovery from tab storage.');
      intents.write(key, { ...intent, failure: interrupted });
      return false;
    }
  };
  const run = async (intent: PublisherIntent<Result, Progress>, replaying = false) => {
    intents.write(key, intent);
    setRejected(undefined);
    let result: Result;
    try {
      result = await command.run(intent.operation, intent.key);
    } catch (error) {
      if (!isCurrent()) return;
      // Authorization and admission refusals can precede receipt lookup on a retry.
      const blockedBeforeReceipt =
        replaying &&
        intent.settle !== undefined &&
        error instanceof ApiError &&
        ([401, 403, 429].includes(error.status) || error.code === 'idempotency_key_reused');
      const failure = blockedBeforeReceipt ? interrupted : publisherFailure(error);
      if (failure.uncertain) intents.write(key, { ...intent, failure });
      else if (settle(intent, { failure })) setRejected({ scope, failure });
      onFailure?.(failure);
      return;
    }
    if (!isCurrent()) return;
    if (settle(intent, { result })) onSuccess(result);
  };
  // An earlier view or authorization may have sent the request before it was
  // cancelled. Its owner must explicitly retry the original operation.
  const pending = saved?.attempt === scope && saved.failure === undefined;
  const failure =
    saved === undefined
      ? rejected?.scope === scope
        ? rejected.failure
        : restored && interrupted
      : (saved.failure ?? (pending ? undefined : interrupted));
  const canRun = () => allowed && isCurrent();
  const admit = async (
    prepare: (requestKey: string) => Omit<PublisherRequest<Result, Progress>, 'key'>,
  ) => {
    if (!canRun() || intents.read(key) || restored) return;
    const requestKey = crypto.randomUUID();
    let request;
    try {
      request = prepare(requestKey);
    } catch {
      console.warn('Could not retain Trigger command in tab storage.');
      setRejected({ scope, failure: recoveryUnavailable });
      return;
    }
    await run({ ...request, key: requestKey, attempt: scope });
  };
  return {
    pending,
    failure,
    hasIntent: saved !== undefined || restored !== undefined,
    locked: !allowed || saved !== undefined || restored !== undefined,
    submit: (operation: PublisherOperation<Result, Progress>) => admit(() => ({ operation })),
    submitRetained: admit,
    clearFailure: () => {
      if (canRun() && intents.read(key) === undefined) setRejected(undefined);
    },
    retry: () => {
      if (!canRun()) return;
      const intent = intents.read(key);
      if (intent && (intent.attempt !== scope || intent.failure !== undefined))
        void run({ ...intent, attempt: scope, failure: undefined }, true);
      else if (!intent && restored) void run({ ...restored, attempt: scope }, true);
    },
  };
}
