import { useCommand } from '../data/command';
import { useScheduledRead } from '../data/readScheduler';
import { useResourceAuthority } from '../data/resourceQuery';
import { useTransientRead } from '../data/transientRead';
import { useAsyncAction } from '../ui/actions/useAsyncAction';
import { AsyncStatus } from '../ui/AsyncStatus';
import { useEffect, useRef, useState } from 'react';
import { useCmaClient } from '../api/context';
import type { AgentDetail } from '../api/types';
import { ConnectionWizard } from '../connections/ConnectionWizard';
import { Button } from '../ui/Button';
import { ScopePicker } from './ScopePicker';
import { REQUIRED_AGENT_SCOPES } from './requiredScopes';
import { accessRequests, AgentAccessError, type AgentAccessRequest } from './accessRequests';
import { useScopeConnections } from './scopeConnections';
import { loadScopeUpdate, saveScopeUpdate, type ScopeUpdateIntent } from './scopeUpdateStorage';

const scopes = (value: readonly string[]) =>
  [...new Set([...REQUIRED_AGENT_SCOPES, ...value])].sort();
const same = (left: readonly string[], right: readonly string[]) =>
  JSON.stringify([...left].sort()) === JSON.stringify([...right].sort());

export function ScopeSettings({
  detail,
  owner,
  active = true,
}: {
  readonly detail: AgentDetail;
  readonly owner?: string;
  readonly active?: boolean;
}) {
  const client = useCmaClient();
  const authority = useResourceAuthority();
  const [saved, setSaved] = useState(() => loadScopeUpdate(owner, detail.id));
  const intent = saved.intent;
  const [granted, setGranted] = useState(() => scopes(detail.reach));
  const [selected, setSelected] = useState<readonly string[]>(intent?.services ?? granted);
  const [error, setError] = useState<string>();
  const [result, setResult] = useState<AgentAccessRequest>();
  const [conflict, setConflict] = useState(false);
  const [connecting, setConnecting] = useState(false);
  const inFlight = useRef<object | undefined>(undefined);
  const cancelReload = useRef<(() => void) | undefined>(undefined);
  const read = useTransientRead();
  const write = useCommand({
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
  const observe = (request: AgentAccessRequest) => {
    setResult(request);
    if (request.status === 'succeeded') {
      remember();
      setGranted([...request.services].sort());
      setSelected([...request.services].sort());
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
      if (request) observeRef.current(request);
      return { value: request };
    },
  });
  const observationError =
    observation.kind === 'error'
      ? 'We couldn’t confirm your tool access changes. Check their status again.'
      : undefined;

  const save = async () => {
    if (inFlight.current || !owner || saved.error || (!intent && !connections.ready)) return;
    const retained = intent ?? {
      key: crypto.randomUUID(),
      services: selected,
      expectedServices: granted,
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
      observe(request);
    } catch (cause) {
      if (
        inFlight.current !== operation ||
        (cause instanceof DOMException && cause.name === 'AbortError')
      )
        return;
      setConflict(cause instanceof AgentAccessError && cause.status === 409);
      setError(
        cause instanceof Error
          ? cause.message
          : 'The update could not be confirmed. Retry the same request.',
      );
    } finally {
      if (inFlight.current === operation) inFlight.current = undefined;
    }
  };

  const reloadAction = useAsyncAction({
    availability: { allowed: true },
    pendingLabel: 'Checking current scope…',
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
        setGranted(scopes(current.reach));
        setSelected(scopes(current.reach));
        setResult(undefined);
        setConflict(false);
        setError(undefined);
        return { kind: 'succeeded', message: 'Current access checked.' };
      } catch (cause) {
        const message =
          cause instanceof Error ? cause.message : 'Current access could not be checked.';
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
  return (
    <div className="agent-settings">
      <ScopePicker
        value={selected}
        granted={granted}
        onChange={(value) => {
          setSelected(value);
          setResult(undefined);
        }}
        replace
        disabled={pending || !!intent || !!saved.error || !owner}
      />
      <p>Save updates the shared key for every Agent in this Sandbox without restarting them.</p>
      {detail.sandbox.status === 'paused' ? (
        <p>The Sandbox is paused. Saved access will be applied when you resume it.</p>
      ) : null}
      {connections.checking ? (
        <AsyncStatus as="p" live="polite">
          Checking service connections…
        </AsyncStatus>
      ) : null}
      {connections.error ? (
        <>
          <p role="alert">{connections.error}</p>
          <Button onClick={connections.retry}>Retry connection check</Button>
        </>
      ) : null}
      {connections.needsConnection ? (
        <>
          {connections.missingServices?.length ? (
            <AsyncStatus as="p" live="polite">
              Verify connections for{' '}
              {connections.missingServices.map((service) => service.display_name).join(', ')} before
              saving.
            </AsyncStatus>
          ) : null}
          <Button onClick={() => setConnecting(true)}>Connect services before saving</Button>
          <Button onClick={connections.retry}>Check connections again</Button>
        </>
      ) : null}
      {intent?.requestId && result?.connection ? (
        <Button onClick={() => setConnecting(true)}>Review service connections</Button>
      ) : null}
      {connecting ? (
        <ConnectionWizard
          target={result?.connection?.target ?? connections.target}
          expectedOwner={owner}
          presentation="dialog"
          description="Connect the selected services, then return here to save the Sandbox scope."
          onCancel={() => setConnecting(false)}
          onReady={(report) => {
            connections.connected(report);
            setConnecting(false);
          }}
        />
      ) : null}
      {saved.error || error || observationError ? (
        <p role="alert">{saved.error ?? error ?? observationError}</p>
      ) : null}
      {result?.status === 'failed' || conflict ? (
        <>
          <p role="alert">
            {result?.error ??
              'Access could not be updated. Reload current access before trying again.'}
          </p>
          <Button disabled={pending} onClick={() => void reloadAction.run()}>
            Reload current scope
          </Button>
        </>
      ) : null}
      {result?.status === 'succeeded' ? (
        <AsyncStatus as="p" live="polite">
          Agent key updated. Your Agent has been notified.
        </AsyncStatus>
      ) : null}
      {intent?.requestId && result?.status !== 'failed' ? (
        <AsyncStatus as="p" live="polite">
          Updating the key and notifying your Agent…
        </AsyncStatus>
      ) : null}
      <Button
        variant="primary"
        disabled={
          pending ||
          !owner ||
          !!saved.error ||
          !!intent?.requestId ||
          conflict ||
          (!intent && (!changed || !connections.ready))
        }
        onClick={() => void save()}
      >
        {pending
          ? 'Saving scope…'
          : intent && !intent.requestId
            ? 'Retry scope update'
            : 'Save scope'}
      </Button>
    </div>
  );
}
