import { useConcurrentCommands } from '../data/command';
import { useCallback, useEffect, useEffectEvent, useRef, useState } from 'react';
import { settingsFailure, settingsWriteFailure, type SettingsFailure } from './settingsFailure';
import { settingsJournalError, type SettingsIntentJournal } from './settingsIntent';
import {
  watchRead,
  useReadRuntime,
  type ReadResult,
  type ReadSubscription,
} from '../data/readScheduler';
import { useResourceAuthority, resourceScopeId } from '../data/resourceQuery';
import { retrySchedule } from './transport/readRetry';
import {
  completeStoredIntent,
  hideDeniedContent,
  refreshedProposal,
  type WriteIntent,
  type Intent,
  type EditorState,
} from './settingsEditorState';

export interface SettingsEditorAdapter<View, Proposal, Body> {
  readonly resource: {
    source: object;
    agentId: string;
    viewerId?: string;
    operation: 'settings' | 'rename' | 'prompt';
  };
  update(body: Body, options: { signal: AbortSignal; idempotencyKey: string }): Promise<View>;
  proposal(view: View): Proposal;
  body(view: View, proposal: Proposal): Body;
  equal(left: Proposal, right: Proposal): boolean;
  pending(view: View): boolean;
  readonly mergeFields?: readonly (keyof Proposal)[];
  retention?: {
    journal(): SettingsIntentJournal<Body>;
    proposal(body: Body): Proposal;
    emptyReentry?: Proposal;
  };
}

export function useSettingsEditor<View, Proposal, Body>(
  adapter: SettingsEditorAdapter<View, Proposal, Body>,
  readSettings: ((signal: AbortSignal) => Promise<View>) | undefined,
  active = true,
  { finishAdmittedOnReadRefresh = false }: { finishAdmittedOnReadRefresh?: boolean } = {},
) {
  const [state, setState] = useState<EditorState<View, Proposal, Body>>({
    refreshRequired: false,
    editRevision: 0,
    reading: false,
    saving: false,
    confirmed: false,
    retryAt: 0,
  });
  // Callbacks use the same serialized state even before React paints a second click.
  const current = useRef(state);
  const publish = useCallback((change: (previous: typeof state) => typeof state) => {
    current.current = change(current.current);
    setState(current.current);
  }, []);
  const request = useRef<AbortSignal | undefined>(undefined);
  const startWrite = useConcurrentCommands(undefined, { finishAdmittedOnReadRefresh });
  const writeReadScope = finishAdmittedOnReadRefresh ? undefined : readSettings !== undefined;
  const mutation = useRef<{ cancel: () => void; signal: AbortSignal } | undefined>(undefined);
  const journal = useRef<SettingsIntentJournal<Body> | undefined>(undefined);
  const readRuntime = useReadRuntime();
  const authorityContext = useResourceAuthority();
  type Sample = { kind: 'snapshot'; view: View } | { kind: 'failure'; failure: SettingsFailure };
  const observer = useRef<ReadSubscription<Sample | undefined>>(undefined);
  const { source, agentId, viewerId, operation } = adapter.resource;
  const canRead =
    active &&
    authorityContext.enabled &&
    readSettings !== undefined &&
    (authorityContext.subject === undefined ||
      viewerId === undefined ||
      authorityContext.subject === viewerId);
  const load = useEffectEvent((signal: AbortSignal) => {
    if (!readSettings) throw new DOMException('Read unavailable.', 'AbortError');
    return readSettings(signal);
  });
  useEffect(() => {
    if (!state.retryAt) return;
    const timer = setTimeout(
      () =>
        publish((previous) =>
          previous.retryAt === state.retryAt ? { ...previous, retryAt: 0 } : previous,
        ),
      Math.max(0, state.retryAt - Date.now()),
    );
    return () => clearTimeout(timer);
  }, [state.retryAt, publish]);
  useEffect(() => {
    if (!state.confirmed) return;
    const timer = setTimeout(
      () => publish((previous) => ({ ...previous, confirmed: false })),
      3000,
    );
    return () => clearTimeout(timer);
  }, [state.confirmed, publish]);
  useEffect(() => {
    if (!active) return;
    try {
      if (adapter.retention) {
        journal.current = adapter.retention.journal();
        const restored = journal.current.read();
        if (restored && !current.current.intent) {
          const intent: Intent<Proposal, Body> =
            'recover' in restored
              ? { ...restored, phase: 'reenter' }
              : {
                  ...restored,
                  proposal: adapter.retention.proposal(restored.body),
                  phase: 'uncertain',
                };
          publish((previous) => ({
            ...previous,
            intent,
            failure: settingsFailure(undefined),
            refreshRequired: true,
            retryAt: restored.retryAt && restored.retryAt > Date.now() ? restored.retryAt : 0,
          }));
        }
      }
    } catch {
      publish((previous) => ({ ...previous, storageBlocked: true }));
    }
    return () => {
      journal.current = undefined;
      const write = mutation.current;
      write?.cancel();
      if (write && request.current === write.signal) request.current = undefined;
      mutation.current = undefined;
      publish((previous) => ({
        ...previous,
        saving: false,
        ...(previous.intent?.phase === 'sending'
          ? {
              intent: { ...previous.intent, phase: 'uncertain' as const },
              failure: settingsFailure(undefined),
              refreshRequired: true,
            }
          : {}),
      }));
    };
  }, [adapter, active, publish, startWrite, writeReadScope]);
  useEffect(() => {
    if (!canRead) return;
    let failures = 0;
    let delivered: Sample | undefined;
    let editRevision = current.current.editRevision;
    const read = watchRead(
      readRuntime,
      {
        identity: [
          authorityContext.subject ?? viewerId ?? null,
          authorityContext.epoch,
          'manager',
          'agent',
          agentId,
          operation,
          resourceScopeId(source),
        ],
        resourceClass: 'conversation',
        activity: 'pending',
        enabled: true,
        forgetOnDispose: true,
        read: async (signal): Promise<ReadResult<Sample | undefined>> => {
          const delay = Math.max(current.current.retryAt - Date.now(), request.current ? 100 : 0);
          if (delay > 0) {
            const due = Date.now() + delay;
            return { value: undefined, recovery: { kind: 'pending', nextAt: due, retryAt: due } };
          }
          try {
            const view = await load(signal);
            signal.throwIfAborted();
            failures = 0;
            const pending = adapter.pending(view) || current.current.intent?.phase === 'pending';
            return {
              value: { kind: 'snapshot', view },
              recovery: {
                kind: 'pending',
                nextAt: pending ? Date.now() + 2000 : undefined,
                hintAt: Date.now() + (pending ? 2000 : 1000),
              },
            };
          } catch (cause) {
            signal.throwIfAborted();
            const failure = settingsFailure(cause, true);
            const due =
              Date.now() +
              (failure.kind === 'denied'
                ? failure.retryAfterMs
                : retrySchedule(cause, ++failures).next);
            return {
              value: { kind: 'failure', failure },
              recovery: {
                kind: 'pending',
                nextAt: failure.kind === 'denied' ? undefined : due,
                retryAt: due,
              },
            };
          }
        },
      },
      (observation) => {
        const reading =
          observation.kind === 'pending' ||
          (observation.kind === 'ready' && observation.refreshing);
        if (reading !== current.current.reading) {
          if (reading) editRevision = current.current.editRevision;
          publish((previous) => ({ ...previous, reading }));
        }
        if (observation.kind !== 'ready' || observation.refreshing) return;
        const sample = observation.result.value;
        if (!sample || sample === delivered) return;
        delivered = sample;
        if (sample.kind === 'failure') {
          const { failure } = sample;
          publish((previous) => {
            const next = {
              ...previous,
              failure,
              confirmed: false,
              refreshRequired: true,
              retryAt: failure.retryAfterMs ? Date.now() + failure.retryAfterMs : 0,
            };
            return failure.kind === 'denied' && adapter.retention?.emptyReentry !== undefined
              ? hideDeniedContent(next, journal.current)
              : next;
          });
          return;
        }
        const next = sample.view;
        const proposal = adapter.proposal(next);
        publish((previous) => {
          const intent = previous.intent;
          // The first read can race the runtime. Recheck a mismatch once, then
          // let the user retry instead of polling a superseded receipt forever.
          const done = intent?.phase === 'pending' && !adapter.pending(next);
          const confirmed = done && adapter.equal(intent.proposal, proposal);
          const settled =
            confirmed ||
            (done && previous.snapshot !== undefined && !adapter.pending(previous.snapshot));
          const failure =
            intent && !(intent.phase === 'reenter' && previous.failure?.kind === 'denied')
              ? previous.failure
              : undefined;
          return {
            ...previous,
            snapshot: next,
            proposal: intent
              ? (previous.proposal ??
                (intent.phase === 'reenter' ? adapter.retention?.emptyReentry : intent.proposal))
              : refreshedProposal(adapter, previous, proposal, editRevision),
            editsDuringRead: undefined,
            intent: settled ? undefined : intent,
            confirmed: confirmed || previous.confirmed,
            storageBlocked:
              previous.storageBlocked ||
              (settled && !completeStoredIntent(journal.current, intent.key)),
            failure: !settled
              ? failure
              : confirmed
                ? undefined
                : {
                    kind: 'conflict',
                    message: 'Settings changed. Review your changes and try again.',
                    retryAfterMs: 0,
                  },
            refreshRequired: false,
          };
        });
      },
    );
    observer.current = read;
    return () => {
      read.dispose();
      if (observer.current === read) observer.current = undefined;
      publish((previous) => ({ ...previous, reading: false }));
    };
  }, [
    adapter,
    canRead,
    publish,
    readRuntime,
    authorityContext.subject,
    authorityContext.epoch,
    authorityContext.session,
    source,
    agentId,
    viewerId,
    operation,
  ]);

  const apply = async (selection?: Proposal): Promise<View | undefined> => {
    const previous = current.current;
    const { snapshot } = previous;
    const proposal = selection ?? previous.proposal;
    if (
      !active ||
      !readSettings ||
      request.current ||
      previous.reading ||
      snapshot === undefined ||
      proposal === undefined ||
      previous.refreshRequired ||
      previous.storageBlocked ||
      previous.intent?.phase === 'pending' ||
      adapter.pending(snapshot) ||
      Date.now() < previous.retryAt
    )
      return;
    const operation = startWrite(async (signal): Promise<View | undefined> => {
      try {
        let retained: WriteIntent<Proposal, Body>;
        try {
          const intent = previous.intent;
          const candidate = () => adapter.body(snapshot, proposal);
          const body =
            intent?.phase === 'reenter'
              ? await intent.recover(candidate())
              : (intent?.body ?? candidate());
          if (signal.aborted) return;
          if (body === undefined) {
            const failure = {
              kind: 'invalid',
              message: 'Enter the original system prompt exactly to retry this request.',
              retryAfterMs: 0,
            } satisfies SettingsFailure;
            publish((value) => ({ ...value, failure }));
            return;
          }
          retained = {
            key: intent?.key ?? crypto.randomUUID(),
            startedAt: intent?.startedAt ?? Date.now(),
            body,
            proposal: intent && intent.phase !== 'reenter' ? intent.proposal : proposal,
            phase: 'sending',
          };
          const reservation = journal.current?.reserve(
            { key: retained.key, body: retained.body, startedAt: retained.startedAt },
            signal,
          );
          if (reservation) await reservation;
          if (signal.aborted) return;
        } catch {
          if (!signal.aborted) publish((value) => ({ ...value, storageBlocked: true }));
          return;
        }
        publish((value) => ({ ...value, intent: retained }));
        const next = await adapter.update(retained.body, {
          signal: signal,
          idempotencyKey: retained.key,
        });
        if (signal.aborted) return;
        const pending = adapter.pending(next);
        const storageBlocked = !pending && !completeStoredIntent(journal.current, retained.key);
        publish((value) => ({
          ...value,
          snapshot: next,
          proposal:
            value.proposal !== undefined && adapter.equal(value.proposal, retained.proposal)
              ? adapter.proposal(next)
              : value.proposal,
          intent: pending
            ? { ...retained, proposal: adapter.proposal(next), phase: 'pending' }
            : undefined,
          confirmed: !pending,
          storageBlocked,
          retryAt: 0,
        }));
        if (pending) observer.current?.refresh('user');
        return next;
      } catch (cause) {
        if (signal.aborted) return;
        const retained = current.current.intent;
        if (retained?.phase !== 'sending') return;
        const failure = settingsWriteFailure(cause, previous.intent !== undefined);
        const retryAt = failure.retryAfterMs ? Date.now() + failure.retryAfterMs : 0;
        let storageBlocked = false;
        if (failure.outcome === 'rejected') {
          storageBlocked = !completeStoredIntent(journal.current, retained.key);
        } else if (retryAt) {
          try {
            journal.current?.defer(retained.key, retryAt);
          } catch {
            storageBlocked = true;
          }
        }
        publish((value) => {
          const next: EditorState<View, Proposal, Body> = {
            ...value,
            failure,
            storageBlocked,
            intent:
              failure.outcome === 'unconfirmed' ? { ...retained, phase: 'uncertain' } : undefined,
            refreshRequired: failure.refreshRequired,
            retryAt,
          };
          return failure.kind === 'denied' && adapter.retention?.emptyReentry !== undefined
            ? hideDeniedContent(next, journal.current)
            : next;
        });
      }
    });
    mutation.current = operation;
    request.current = operation.signal;
    publish((value) => ({
      ...value,
      saving: true,
      failure: undefined,
      confirmed: false,
    }));
    try {
      return await operation.result;
    } catch (error) {
      if (!operation.signal.aborted) throw error;
      return undefined;
    } finally {
      if (request.current === operation.signal) request.current = undefined;
      if (mutation.current === operation) mutation.current = undefined;
      if (!operation.signal.aborted) publish((value) => ({ ...value, saving: false }));
    }
  };
  const edit = (proposal: Proposal) => {
    if (
      current.current.saving ||
      (current.current.intent && current.current.intent.phase !== 'reenter')
    )
      return;
    publish((previous) => {
      const before = previous.proposal;
      let editsDuringRead = previous.editsDuringRead;
      if (previous.reading && before != null && proposal != null && adapter.mergeFields) {
        // A field changed during the read can return to its old value while the
        // server changes it concurrently. Keep that edit until a read succeeds.
        const changed = adapter.mergeFields.filter((field) => before[field] !== proposal[field]);
        editsDuringRead = new Set([...(editsDuringRead ?? []), ...changed]);
      }
      return {
        ...previous,
        proposal,
        failure:
          previous.failure?.kind === 'invalid' &&
          !previous.intent &&
          previous.snapshot !== undefined &&
          adapter.equal(proposal, adapter.proposal(previous.snapshot))
            ? undefined
            : previous.failure,
        editRevision: previous.editRevision + 1,
        editsDuringRead,
        confirmed: false,
      };
    });
  };
  const waiting = state.retryAt > 0;
  const pending =
    state.intent?.phase === 'pending' ||
    (state.snapshot !== undefined && adapter.pending(state.snapshot));
  return {
    ...state,
    failure: state.storageBlocked
      ? ({
          kind: 'retry',
          message: settingsJournalError,
          retryAfterMs: 0,
        } satisfies SettingsFailure)
      : state.failure,
    edit,
    apply,
    refresh: () => observer.current?.refresh('user'),
    waiting,
    pending,
    busy: state.reading || state.saving,
    locked:
      state.saving || (state.intent !== undefined && state.intent.phase !== 'reenter') || pending,
    canApply:
      active &&
      readSettings !== undefined &&
      !state.reading &&
      !state.saving &&
      !state.refreshRequired &&
      !state.storageBlocked &&
      !waiting &&
      !pending,
  };
}
