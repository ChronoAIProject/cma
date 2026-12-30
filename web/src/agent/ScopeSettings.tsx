import { useSessionMutation } from '../data/command';
import { useScheduledRead } from '../data/readScheduler';
import { useResourceAuthority } from '../data/resourceQuery';
import { useTransientRead } from '../data/transientRead';
import { useAsyncAction } from '../ui/actions/useAsyncAction';
import { useEffect, useRef, useState, type SetStateAction } from 'react';
import { useCmaClient } from '../api/context';
import type { AgentDetail } from '../api/types';
import { REQUIRED_AGENT_SCOPES } from './requiredScopes';
import { accessRequests, AgentAccessError, type AgentAccessRequest } from './accessRequests';
import { useScopeConnections } from './scopeConnections';
import {
  loadScopeUpdate,
  saveScopeUpdate,
  type ScopeObservation,
  type ScopeUpdateIntent,
} from './scopeUpdateStorage';

const scopes = (value: readonly string[]) =>
  [...new Set([...REQUIRED_AGENT_SCOPES, ...value])].sort();
const same = (left: readonly string[], right: readonly string[]) =>
  JSON.stringify([...left].sort()) === JSON.stringify([...right].sort());

type ScopeDraft = {
  readonly added: readonly string[];
  readonly removed: readonly string[];
};

function applyDraft(granted: readonly string[], draft: ScopeDraft | undefined) {
  if (!draft) return granted;
  return [
    ...granted.filter((service) => !draft.removed.includes(service)),
    ...draft.added.filter((service) => !granted.includes(service)),
  ];
}

export function useScopeSettings({
  detail,
  owner,
  active = true,
  observedServices = detail.reach,
  observedRevision,
}: {
  readonly detail: AgentDetail;
  readonly observedRevision: number;
  readonly observedServices?: readonly string[];
  readonly owner?: string;
  readonly active?: boolean;
}) {
  const client = useCmaClient();
  const authority = useResourceAuthority();
  const [saved, setSaved] = useState(() => loadScopeUpdate(owner, detail.id));
  const intent = saved.intent;
  const observed = scopes(observedServices);
  const [confirmed, setConfirmed] = useState<{
    readonly observation: ScopeObservation;
    readonly services: readonly string[];
  }>();
  const useConfirmation =
    confirmed !== undefined &&
    confirmed.observation.revision === observedRevision &&
    same(confirmed.observation.services, observed);
  if (confirmed && !useConfirmation) setConfirmed(undefined);
  const granted = useConfirmation ? confirmed.services : observed;
  const [draft, setDraft] = useState<ScopeDraft>();
  const selected = intent?.services ?? applyDraft(granted, draft);
  const [error, setError] = useState<string>();
  const [result, setResult] = useState<AgentAccessRequest>();
  const [conflict, setConflict] = useState(false);
  const inFlight = useRef<object | undefined>(undefined);
  const cancelReload = useRef<(() => void) | undefined>(undefined);
  const read = useTransientRead();
  const write = useSessionMutation({
    send: (retained: ScopeUpdateIntent, { signal, idempotencyKey }) =>
      accessRequests.replace(
        detail.id,
        retained.services,
        retained.expectedServices,
        idempotencyKey,
        signal,
      ),
  });
  const changed = !same(selected, granted);
  const connections = useScopeConnections(detail.id, owner, selected, active && changed && !intent);
  useEffect(
    () => () => {
      inFlight.current = undefined;
      cancelReload.current?.();
      cancelReload.current = undefined;
    },
    [detail.id, owner, read],
  );

  const remember = (value?: ScopeUpdateIntent) => {
    if (!owner) throw new Error('Your account could not be verified. Open the Agent again.');
    saveScopeUpdate(owner, detail.id, value);
    setSaved(value ? { intent: value } : {});
  };
  const observe = (request: AgentAccessRequest, observation: ScopeObservation | undefined) => {
    setResult(request);
    if (request.status === 'succeeded') {
      remember();
      if (observation) setConfirmed({ observation, services: scopes(request.services) });
      setDraft(undefined);
    }
  };
  const observeRef = useRef(observe);
  useEffect(() => {
    observeRef.current = observe;
  });
  const requestId = intent?.requestId;
  const settled =
    result?.id === requestId &&
    (result?.status === 'succeeded' || result?.status === 'failed' || result?.status === 'denied');
  const { observation } = useScheduledRead({
    identity: [
      owner ?? null,
      authority.epoch,
      'manager',
      'agent',
      detail.id,
      'scope-update',
      requestId ?? null,
    ],
    resourceClass: 'operation',
    activity: 'pending',
    enabled:
      active &&
      !!owner &&
      !!requestId &&
      !settled &&
      authority.enabled &&
      (authority.subject === undefined || authority.subject === owner),
    read: async (signal) => {
      const requests = await accessRequests.list(detail.id, signal);
      signal.throwIfAborted();
      const request = requests.find(
        ({ id, agent_id }) => id === requestId && agent_id === detail.id,
      );
      if (request) observeRef.current(request, intent?.observation);
      return { value: request };
    },
  });
  const observationError =
    observation.kind === 'error'
      ? 'We couldn’t confirm your tool access changes. Check their status again.'
      : undefined;

  const save = async () => {
    if (
      !active ||
      inFlight.current ||
      !owner ||
      saved.error ||
      conflict ||
      (!intent && !connections.ready)
    )
      return;
    const retained = intent ?? {
      key: crypto.randomUUID(),
      services: selected,
      expectedServices: granted,
      observation: { revision: observedRevision, services: observed },
    };
    if (retained.requestId) return;
    try {
      remember(retained);
    } catch {
      setError(
        'The scope update could not be saved. Restore browser session storage before retrying.',
      );
      return;
    }
    const operation = {};
    inFlight.current = operation;
    setError(undefined);
    try {
      const request = await write.run(retained, retained.key);
      if (inFlight.current !== operation) return;
      remember({ ...retained, requestId: request.id });
      observe(request, retained.observation);
    } catch (cause) {
      if (
        inFlight.current !== operation ||
        (cause instanceof DOMException && cause.name === 'AbortError')
      )
        return;
      const stale = cause instanceof AgentAccessError && cause.status === 409;
      setConflict(stale);
      if (!stale) setError('We couldn’t confirm the tool access change. Check its status again.');
    } finally {
      if (inFlight.current === operation) inFlight.current = undefined;
    }
  };

  const reloadAction = useAsyncAction({
    availability: { allowed: true },
    pendingLabel: 'Checking tool access…',
    unknownMessage: 'Current access could not be checked.',
    reportUnexpectedError: (cause) =>
      console.warn('Could not reload Agent scope.', {
        reason: cause instanceof Error ? cause.name : 'unknown',
      }),
    async execute() {
      if (inFlight.current) return { kind: 'rejected', message: 'An update is in progress.' };
      const request = read(owner, (signal) => client.readAgent(detail.id, { signal }));
      inFlight.current = request;
      cancelReload.current = request.cancel;
      try {
        const current = await request.result;
        if (inFlight.current !== request)
          return { kind: 'rejected', message: 'The Agent changed.' };
        remember();
        setConfirmed({
          observation: { revision: observedRevision, services: observed },
          services: scopes(current.reach),
        });
        setDraft(undefined);
        setResult(undefined);
        setConflict(false);
        setError(undefined);
        return { kind: 'succeeded', message: 'Current access checked.' };
      } catch {
        const message = 'Current tool access could not be checked.';
        if (inFlight.current === request) setError(message);
        return { kind: 'rejected', message };
      } finally {
        if (inFlight.current === request) {
          inFlight.current = undefined;
          cancelReload.current = undefined;
        }
      }
    },
  });
  const pending = write.isPending || reloadAction.busy;
  const locked = !active || pending || !owner || Boolean(saved.error || intent);
  const choose = (selection: SetStateAction<readonly string[]>) => {
    if (locked) return;
    setDraft((current) => {
      const next =
        typeof selection === 'function' ? selection(applyDraft(granted, current)) : selection;
      if (same(next, granted)) return undefined;
      return {
        added: next.filter((service) => !granted.includes(service)),
        removed: granted.filter((service) => !next.includes(service)),
      };
    });
    setResult(undefined);
  };
  return {
    granted,
    selected,
    pending,
    locked,
    intent,
    result,
    connections,
    needsReload: conflict || result?.status === 'failed' || result?.status === 'denied',
    error: saved.error
      ? 'The saved tool update could not be recovered.'
      : (error ?? observationError),
    canSave:
      active &&
      !pending &&
      !!owner &&
      !saved.error &&
      !intent?.requestId &&
      !conflict &&
      (Boolean(intent) || (changed && connections.ready)),
    remove(service: string) {
      if (REQUIRED_AGENT_SCOPES.some((required) => required === service)) return;
      choose((previous) => previous.filter((id) => id !== service));
    },
    choose,
    discard: () => choose(granted),
    save,
    reload: () => void reloadAction.run(),
  };
}
