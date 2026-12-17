import { isIdentityChanged } from './identity';
import { rateLimitDelay } from './readRetry';
import { useCallback, useEffect, useLayoutEffect, useMemo, useRef, useState } from 'react';
import type { AgentV2Session } from './client';
import type { ConfirmedQueuedEdit, QueuedInputIntent } from './queuedInputJournal';
import { queuedInputFeedback, sendQueuedInputIntent } from './queuedInputs';
import { recoverQueuedCancellation } from './queuedCancellation';
import { watchRecovery, useReadRuntime } from '../../data/readScheduler';
import { useResourceAuthority, resourceScopeId } from '../../data/resourceQuery';
import { QueuedCommandTracker } from './queuedCommandTracker';
import type { QueuedInputOutcome } from './queuedCommandOutcomes';
import { useActiveCommandReview } from './activeCommandReview';
import { useCommandReviews } from './commandReviews';
import type { ConversationMessage, ConversationState } from '../model';

export interface QueuedInputRow {
  readonly responseId: string;
  readonly commandId: string;
  readonly revision: number;
  readonly input: string;
  readonly busy?: boolean;
  readonly error?: string;
  readonly needsRecovery?: boolean;
  readonly pendingEdit?: string;
}
export interface QueuedInputsControl {
  readonly observing?: boolean;
  readonly items: readonly QueuedInputRow[];
  readonly outcomes: readonly QueuedInputOutcome[];
  readonly confirmedEdits?: ReadonlyMap<string, ConfirmedQueuedEdit>;
  readonly managedCommandIds: ReadonlySet<string>;
  readonly error?: string;
  readonly edit: (item: QueuedInputRow, input: string) => Promise<void>;
  readonly remove: (item: QueuedInputRow) => Promise<void>;
  readonly recover: (item: QueuedInputRow) => Promise<void>;
  readonly unappliedEdits?: readonly { key: string; text: string }[];
  readonly dismissUnappliedEdit?: (key: string) => void;
  readonly refresh: () => void;
}

export function useQueuedInputs(
  session: AgentV2Session | undefined,
  enabled: boolean,
  activeTurn: boolean,
  eventRevision: string,
  onIdentityChange: (error: unknown) => boolean,
  requestRevision = 0,
  messages?: readonly ConversationMessage[],
  binding?: ConversationState['responseBinding'],
  reconnectRevision = 0,
): QueuedInputsControl {
  const { current: discovery, setRevision: setReviewRevision } = useCommandReviews(
    session,
    binding,
    onIdentityChange,
    enabled,
  );
  const review = useActiveCommandReview(
    discovery?.absent ? session : undefined,
    binding,
    onIdentityChange,
  );
  const { epoch, session: authority } = useResourceAuthority();
  const [firstQueueEpoch, setFirstQueueEpoch] = useState<number>();
  if (firstQueueEpoch === undefined && enabled && session) setFirstQueueEpoch(epoch);
  const tracker = useMemo(
    () => session && new QueuedCommandTracker(session, epoch),
    [session, epoch],
  );
  const lifetime = useMemo(
    () =>
      enabled && tracker
        ? {
            tracker,
            initial:
              firstQueueEpoch === undefined || firstQueueEpoch === epoch
                ? tracker.restore()
                : undefined,
          }
        : undefined,
    [tracker, enabled, epoch, firstQueueEpoch],
  );
  const [stored, setStored] = useState<{
    lifetime: NonNullable<typeof lifetime>;
    view: ReturnType<QueuedCommandTracker['snapshot']>;
  }>();
  const [operations, setOperations] = useState<{
    tracker?: QueuedCommandTracker;
    busy: ReadonlySet<string>;
    errors: ReadonlyMap<string, string>;
  }>({ tracker, busy: new Set(), errors: new Map() });
  const actions = useRef(new Map<string, AbortController>());
  const errors = useRef(new Map<string, string>());
  const active = useRef(activeTurn);
  const scope = useRef({ lifetime, messages, binding });
  useLayoutEffect(() => {
    active.current = activeTurn;
    scope.current = { lifetime, messages, binding };
  }, [lifetime, activeTurn, messages, binding]);
  const readRuntime = useReadRuntime();
  const schedule =
    useRef<(reason: 'user' | 'mutation' | 'event', retry?: boolean) => void>(undefined);
  const refreshQueue = useCallback(() => schedule.current?.('mutation'), []);
  const refresh = useCallback(
    (retry = false) => {
      schedule.current?.('user', retry);
      setReviewRevision((revision) => revision + 1);
    },
    [setReviewRevision],
  );
  const refreshStatus = useCallback(() => refresh(), [refresh]);
  const observed = useRef({
    tracker,
    lifetime,
    eventRevision,
    hintSequence: 0,
    coveredHintSequence: 0,
    activeTurn,
    requestRevision,
    reconnectRevision,
  });
  const current = stored?.lifetime === lifetime ? stored?.view : lifetime?.initial;
  const bump = useCallback(
    () =>
      setOperations({
        tracker,
        busy: new Set(actions.current.keys()),
        errors: new Map(errors.current),
      }),
    [tracker],
  );
  const local = operations.tracker === tracker ? operations : undefined;
  const publish = useCallback(() => {
    if (lifetime && scope.current.lifetime === lifetime)
      setStored({ lifetime, view: lifetime.tracker.snapshot() });
  }, [lifetime]);
  useLayoutEffect(() => {
    if (authority?.aborted) return;
    const committed = scope.current;
    if (committed.lifetime?.tracker.observeTranscript(committed.messages, committed.binding))
      publish();
  }, [authority, lifetime, messages, binding, publish]);

  useEffect(() => {
    errors.current.clear();
    bump();
    const pending = actions.current;
    return () => {
      for (const request of pending.values()) request.abort();
      pending.clear();
    };
  }, [session, enabled, bump]);

  useEffect(() => {
    if (!lifetime || !session) return;
    const { tracker } = lifetime;
    tracker.refresh();
    let discoveryPending = true;
    let awaitingInitialList = true;
    let failures = 0;
    const observer: ReturnType<typeof watchRecovery> = watchRecovery<
      { lifetime: typeof lifetime } & (
        | {
            kind: 'view';
            view: ReturnType<QueuedCommandTracker['snapshot']>;
            resolved: readonly string[];
          }
        | { kind: 'identity-changed'; error: unknown }
      )
    >(
      readRuntime,
      {
        notBefore: tracker.retryAt || undefined,
        refetchOnMount: 'always',
        identity: [
          session.owner,
          tracker.epoch,
          'responses',
          'agent',
          session.journal.agentId,
          'queued-inputs',
          resourceScopeId(session.journal),
        ],
      },
      async (signal, deliver) => {
        let changed = false;
        const resolved: string[] = [];
        const identityChanged = (error: unknown) => {
          if (!changed && isIdentityChanged(error)) {
            changed = true;
            deliver({ lifetime, kind: 'identity-changed', error });
          }
          return changed;
        };
        const current = () => !signal.aborted && scope.current.lifetime === lifetime;
        try {
          const result = await tracker.observe(
            signal,
            () => active.current,
            identityChanged,
            (responseId) => resolved.push(responseId),
            current,
            {
              onAuthorize() {
                discoveryPending = true;
              },
              onDispatch() {
                discoveryPending = true;
                awaitingInitialList = false;
                const { hintSequence } = observed.current;
                const acknowledge = observer.captureEvent();
                return () => {
                  if (observed.current.tracker === tracker)
                    observed.current.coveredHintSequence = hintSequence;
                  acknowledge();
                };
              },
              onPublish() {
                discoveryPending = false;
                deliver({ lifetime, kind: 'view', view: tracker.snapshot(), resolved });
              },
            },
          );
          if (!current() || changed) return;
          discoveryPending = false;
          deliver({ lifetime, kind: 'view', view: tracker.snapshot(), resolved });
          failures = 0;
          return result;
        } catch (error) {
          if (!current() || changed || identityChanged(error)) return;
          discoveryPending = false;
          const next = rateLimitDelay(error, Math.min(2000 * 2 ** ++failures, 10000), failures);
          deliver({
            kind: 'view',
            lifetime,
            resolved,
            view: {
              ...tracker.snapshot(),
              error: 'The message queue could not be refreshed. Your messages are retained.',
            },
          });
          return { next, cooldown: next, failed: true };
        }
      },
      (evidence) => {
        if (scope.current.lifetime !== lifetime || evidence.lifetime !== lifetime) return;
        if (evidence.kind === 'identity-changed') {
          setStored(undefined);
          onIdentityChange(evidence.error);
          return;
        }
        const { view, resolved } = evidence;
        let changed = false;
        for (const responseId of resolved) changed = errors.current.delete(responseId) || changed;
        if (changed) bump();
        setStored({ lifetime, view });
      },
    );
    const refresh: NonNullable<typeof schedule.current> = (reason, retry) => {
      if (reason === 'user' && discoveryPending) return;
      if (reason !== 'event')
        tracker.refresh(reason === 'mutation' ? 'background' : retry ? 'retry' : 'user');
      if (reason === 'mutation' && awaitingInitialList) return;
      discoveryPending = true;
      observer.refresh(reason);
    };
    schedule.current = refresh;
    const hints = observed.current;
    if (hints.tracker === tracker && hints.hintSequence !== hints.coveredHintSequence)
      refresh('event');
    return () => {
      observer.dispose();
      if (schedule.current === refresh) schedule.current = undefined;
    };
  }, [lifetime, session, onIdentityChange, bump, readRuntime]);

  useEffect(() => {
    const previous = observed.current;
    const sameTracker = previous.tracker === tracker;
    if (!lifetime && sameTracker) return;
    const newHint = previous.eventRevision !== eventRevision;
    observed.current = {
      tracker,
      lifetime,
      eventRevision,
      hintSequence: sameTracker ? previous.hintSequence + Number(newHint) : 0,
      coveredHintSequence: sameTracker ? previous.coveredHintSequence : 0,
      activeTurn,
      requestRevision,
      reconnectRevision,
    };
    if (!lifetime || !sameTracker) return;
    if (
      previous.lifetime === lifetime &&
      (previous.requestRevision !== requestRevision ||
        previous.activeTurn !== activeTurn ||
        previous.reconnectRevision !== reconnectRevision)
    ) {
      schedule.current?.('mutation');
    } else if (newHint) schedule.current?.('event');
  }, [tracker, lifetime, eventRevision, activeTurn, requestRevision, reconnectRevision]);

  let intents: readonly QueuedInputIntent[] = [];
  let unappliedEdits: readonly QueuedInputIntent[] = [];
  let storageError: string | undefined;
  try {
    const journal = enabled ? session?.journal : undefined;
    intents = journal?.queuedInputs.read() ?? [];
    unappliedEdits = journal?.queuedInputs.unappliedEdits() ?? [];
    journal?.queuedInputs.managedCommands();
    const legacy = journal?.queuedCancellation.read();
    if (legacy?.commandId === null) {
      const input = journal?.read();
      intents = [
        ...intents,
        {
          key: legacy.key,
          responseId: legacy.responseId,
          commandId: legacy.body.source_command_id,
          revision: legacy.body.expected_command_revision,
          action: 'remove',
          original:
            input?.receipt?.commandId === legacy.body.source_command_id
              ? input.input
              : 'Queued message awaiting cancellation confirmation.',
        },
      ];
    }
  } catch {
    storageError = 'Queue recovery is unavailable. Refresh status.';
  }
  const items = [...(current?.items ?? [])];
  const unappliedByResponse = new Map(unappliedEdits.map((intent) => [intent.responseId, intent]));
  for (const intent of intents)
    if (!items.some((item) => item.responseId === intent.responseId))
      items.push({
        responseId: intent.responseId,
        commandId: intent.commandId,
        revision: intent.revision,
        input: intent.original,
      });

  const mutate = async (
    item: QueuedInputRow,
    kind: 'edit' | 'remove' | 'recover',
    text?: string,
  ) => {
    if (!session || !tracker || !enabled || actions.current.has(item.responseId) || storageError)
      throw new Error('This queued message cannot be changed right now.');
    const action = kind === 'recover' ? (item.pendingEdit === undefined ? 'remove' : 'edit') : kind;
    const request = new AbortController();
    actions.current.set(item.responseId, request);
    tracker.beginMutation(item);
    errors.current.delete(item.responseId);
    bump();
    let retryingRemoval = false;
    let confirmed = false;
    try {
      // Retention and dispatch are synchronous after this check. Both send
      // paths recheck the account after I/O before settling the journal.
      await session.authorize(request.signal);
      session.journal.queuedInputs.remember([item.commandId]);
      const legacy = session.journal.queuedCancellation.read();
      if (
        kind === 'recover' &&
        legacy?.commandId === null &&
        legacy.responseId === item.responseId
      ) {
        retryingRemoval = legacy.body.source_command_id === item.commandId;
        const result = await recoverQueuedCancellation(session, legacy, request.signal);
        request.signal.throwIfAborted();
        tracker.finishMutation(item, result ? { response: result } : undefined, retryingRemoval);
        publish();
        return;
      }
      const previous = session.journal.queuedInputs
        .read()
        .find((entry) => entry.responseId === item.responseId);
      if (kind !== 'recover' && previous)
        throw new Error('Confirm the pending request for this message first.');
      const intent =
        kind === 'recover'
          ? previous
          : session.journal.queuedInputs.retain({
              key: crypto.randomUUID(),
              responseId: item.responseId,
              commandId: item.commandId,
              revision: item.revision,
              original: item.input,
              action: kind,
              ...(kind === 'edit' ? { text } : {}),
            });
      if (!intent) throw new Error('There is no pending request for this message.');
      retryingRemoval =
        kind === 'recover' && intent.action === 'remove' && intent.commandId === item.commandId;
      const result = await sendQueuedInputIntent(session, intent, request.signal);
      request.signal.throwIfAborted();
      tracker.finishMutation(item, result, retryingRemoval);
      publish();
      confirmed = result !== undefined && kind !== 'recover';
    } catch (error) {
      if (!request.signal.aborted) tracker.finishMutation(item, undefined, retryingRemoval);
      if (!request.signal.aborted && !onIdentityChange(error))
        errors.current.set(item.responseId, queuedInputFeedback[action].uncertain);
      throw error;
    } finally {
      if (actions.current.get(item.responseId) === request) {
        actions.current.delete(item.responseId);
        bump();
        if (confirmed) refreshQueue();
        else refresh(true);
      }
    }
  };
  const outcomes = (enabled && current?.outcomes) || [];
  const reviews = review ? [review] : (discovery?.reviews ?? []);
  const reviewedIds = new Set(reviews.map((item) => item.commandId));
  return {
    observing: lifetime !== undefined,
    managedCommandIds: enabled ? (current?.managedCommandIds ?? new Set()) : new Set(),
    confirmedEdits: enabled ? current?.confirmedEdits : undefined,
    outcomes: reviews.length
      ? [
          ...outcomes.filter((outcome) => !reviewedIds.has(outcome.commandId)),
          ...reviews.map((item) => ({
            ...item,
            input: outcomes.find(
              (outcome) =>
                outcome.commandId === item.commandId && outcome.responseId === item.responseId,
            )?.input,
          })),
        ]
      : outcomes,
    items: enabled
      ? items.map((item) => {
          const stale = unappliedByResponse.get(item.responseId);
          return {
            ...item,
            busy:
              item.busy ||
              local?.busy.has(item.responseId) ||
              (stale?.commandId === item.commandId && item.revision <= stale.revision),
            needsRecovery: intents.some((intent) => intent.responseId === item.responseId),
            pendingEdit: storageError
              ? undefined
              : intents.find(
                  (intent) =>
                    intent.action === 'edit' &&
                    intent.responseId === item.responseId &&
                    intent.commandId === item.commandId,
                )?.text,
            error: local?.errors.get(item.responseId),
          };
        })
      : [],
    unappliedEdits:
      enabled && !storageError
        ? unappliedEdits.flatMap(({ key, text }) =>
            text !== undefined && !intents.some((intent) => intent.key === key)
              ? [{ key, text }]
              : [],
          )
        : [],
    dismissUnappliedEdit: (key) => {
      if (!enabled || !session) return;
      session.journal.queuedInputs.dismissUnappliedEdit(key);
      bump();
    },
    error: enabled ? (storageError ?? current?.error) : undefined,
    edit: (item, input) => mutate(item, 'edit', input),
    remove: (item) => mutate(item, 'remove'),
    recover: (item) => mutate(item, 'recover'),
    refresh: refreshStatus,
  };
}
