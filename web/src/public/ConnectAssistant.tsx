import { createRequestCancellation } from '../api-client/cancellation';
import { AsyncStatus } from '../ui/AsyncStatus';
import { useAsyncAction } from '../ui/actions/useAsyncAction';
import type { ActionOutcome } from '../ui/actions/types';
import { Presence } from '../ui/Presence';
import { useEffect, useRef, useState } from 'react';
import { tabRecoveryGeneration } from '../state/persisted';
import {
  type CreatedServiceConnection,
  type ServiceConnectionMetadata,
  type ServiceConnectionState,
} from '@cma/client';
import { Button } from '../ui/Button';
import { connectionCopy, connectionStates } from '../vocabulary/connect';
import { refusalSentence } from '../vocabulary/errors';
import { publicCopy } from '../vocabulary/needs';
import type { PublicClient } from './client';
import { isUnsettledCommand } from './admission';
import {
  clearConnectionReturn,
  readConnectionReturn,
  rememberConnectionReturn,
} from './connectionReturn';

export function secureSetupUrl(raw: string): string | undefined {
  try {
    const url = new URL(raw);
    return url.protocol === 'https:' && url.username === '' && url.password === ''
      ? url.href
      : undefined;
  } catch {
    return undefined;
  }
}

export function ConnectAssistant({
  client,
  requestId,
  service,
  disabled = false,
  onSatisfied,
  onRecheck,
}: {
  readonly client: PublicClient;
  readonly requestId: string;
  readonly service: ServiceConnectionMetadata;
  readonly disabled?: boolean;
  readonly onSatisfied: (service: string) => void;
  readonly onRecheck: () => void;
}) {
  const [generation] = useState(tabRecoveryGeneration);
  const [handoff, setHandoff] = useState<
    (Omit<CreatedServiceConnection, 'hosted_url'> & { readonly hosted_url?: string }) | undefined
  >(() => readConnectionReturn(requestId, service.service));
  const [state, setState] = useState<ServiceConnectionState | undefined>(
    handoff === undefined ? undefined : 'pending',
  );
  const [blocked, setBlocked] = useState(false);
  const [error, setError] = useState<string>();
  const [verifying, setVerifying] = useState(false);
  const [notConnected, setNotConnected] = useState(false);
  const [pollRevision, setPollRevision] = useState(0);
  const verifyRequested = useRef(false);
  const pollController = useRef<AbortController | undefined>(undefined);
  const popup = useRef<Window | null>(null);
  const command = useRef<{ key: string; intent: string } | undefined>(undefined);
  const live = useRef(true);
  const satisfied = useRef(onSatisfied);
  useEffect(() => {
    satisfied.current = onSatisfied;
  }, [onSatisfied]);
  useEffect(() => {
    live.current = true;
    return () => {
      live.current = false;
      popup.current?.close();
    };
  }, []);

  useEffect(() => {
    if (handoff === undefined) return;
    const controller = createRequestCancellation();
    pollController.current = controller;
    const immediate = verifyRequested.current;
    verifyRequested.current = false;
    let explicitCheck = immediate;
    const startedAt = Date.now();
    const deadline = setTimeout(() => {
      if (controller.signal.aborted) return;
      setError(connectionCopy.timeout);
      setVerifying(false);
      controller.abort();
    }, 300_000);
    let timer: ReturnType<typeof setTimeout> | undefined;
    let failures = 0;
    const poll = async () => {
      if (controller.signal.aborted) return;
      try {
        const status = await client.requests.readConnection(handoff.handoff_id, {
          signal: controller.signal,
        });
        if (controller.signal.aborted) return;
        if (
          status.handoff_id !== handoff.handoff_id ||
          status.launch_id !== requestId ||
          status.service_id !== service.service
        )
          throw new Error();
        setState(status.state);
        setError(undefined);
        failures = 0;
        if (status.state === 'satisfied') {
          setNotConnected(false);
          clearTimeout(deadline);
          if (!explicitCheck) {
            // Returning from NyxID never assigns a sandbox until the user
            // explicitly verifies on this same launch page.
            setState('pending');
            return;
          }
          clearConnectionReturn(requestId, service.service);
          popup.current?.close();
          satisfied.current(service.service);
          return;
        }
        if (status.state !== 'pending') {
          setNotConnected(false);
          clearTimeout(deadline);
          clearConnectionReturn(requestId, service.service);
          popup.current?.close();
          command.current = undefined;
          return;
        }
        if (explicitCheck) setNotConnected(true);
      } catch (cause) {
        if (controller.signal.aborted) return;
        failures += 1;
        setNotConnected(false);
        setError(refusalSentence(cause));
      } finally {
        if (!controller.signal.aborted && explicitCheck) {
          explicitCheck = false;
          setVerifying(false);
        }
      }
      if (Date.now() - startedAt >= 300_000) {
        setError(connectionCopy.timeout);
        return;
      }
      timer = setTimeout(
        () => void poll(),
        Math.min(1500 * 2 ** failures, 15_000, 300_000 - (Date.now() - startedAt)),
      );
    };
    if (immediate) void poll();
    else timer = setTimeout(() => void poll(), 1500);
    return () => {
      controller.abort();
      clearTimeout(timer);
      clearTimeout(deadline);
    };
  }, [client, handoff, requestId, service.service, pollRevision]);

  const connect = async (): Promise<ActionOutcome> => {
    // Open the window during the click so the browser preserves user activation.
    popup.current?.close();
    popup.current = window.open('about:blank', '_blank', 'popup,width=520,height=720');
    if (popup.current !== null) popup.current.opener = null;
    setBlocked(popup.current === null);
    setError(undefined);
    setNotConnected(false);
    if (
      state === 'pending' &&
      handoff?.hosted_url !== undefined &&
      Date.parse(handoff.expires_at) > Date.now()
    ) {
      if (popup.current !== null) popup.current.location.href = handoff.hosted_url;
      return { kind: 'succeeded', message: connectionStates.pending };
    }
    pollController.current?.abort();
    if (handoff !== undefined && Date.parse(handoff.expires_at) <= Date.now())
      command.current = undefined;
    command.current ??= { key: crypto.randomUUID(), intent: crypto.randomUUID() };
    const selected = command.current;
    let result: CreatedServiceConnection;
    try {
      result = await client.requests.createConnection(
        { service_id: service.service, launch_id: requestId, intent_id: selected.intent },
        { idempotencyKey: selected.key },
      );
    } catch (cause) {
      popup.current?.close();
      const unknown = isUnsettledCommand(cause);
      const message = refusalSentence(cause);
      if (live.current) {
        if (!unknown) command.current = undefined;
        setError(message);
      }
      return { kind: unknown ? 'unknown' : 'rejected', message };
    }
    if (live.current) {
      const url = secureSetupUrl(result.hosted_url);
      if (url === undefined) {
        popup.current?.close();
        setError(connectionCopy.invalidUrl);
        return { kind: 'rejected', message: connectionCopy.invalidUrl };
      }
      setHandoff({ ...result, hosted_url: url });
      rememberConnectionReturn(requestId, service.service, result, generation);
      setState('pending');
      if (popup.current !== null && !popup.current.closed) popup.current.location.href = url;
      else setBlocked(true);
    }
    return { kind: 'succeeded', message: connectionStates.pending };
  };
  const connectionAction = useAsyncAction({
    availability: { allowed: true },
    execute: connect,
    reconcile: connect,
    pendingLabel: connectionCopy.connect,
    unknownMessage: connectionCopy.metadataUnavailable,
    reportUnexpectedError: (cause) => {
      if (live.current) setError(refusalSentence(cause));
    },
  });
  const verify = () => {
    if (handoff === undefined || state !== 'pending') {
      onRecheck();
      return;
    }
    setError(undefined);
    setNotConnected(false);
    setVerifying(true);
    verifyRequested.current = true;
    setPollRevision((value) => value + 1);
  };
  const name = service.display_name ?? connectionCopy.unknown;
  const manualUrl = service.setup_url === undefined ? undefined : secureSetupUrl(service.setup_url);
  const pending = state === 'pending';
  return (
    <section className="public-connection" aria-label={connectionCopy.title(name)}>
      <h3>{connectionCopy.title(name)}</h3>
      {service.connection_mode === 'manual' ? (
        <>
          <p>{connectionCopy.manual}</p>
          {manualUrl === undefined ? null : (
            <a href={manualUrl} target="_blank" rel="noopener noreferrer">
              {connectionCopy.connect}
            </a>
          )}
          <Button disabled={disabled} onClick={onRecheck}>
            {connectionCopy.verify}
          </Button>
        </>
      ) : service.connection_mode !== 'hosted' ? (
        <>
          <p>{connectionCopy.metadataUnavailable}</p>
          <Button disabled={disabled} onClick={onRecheck}>
            {publicCopy.checkAgain}
          </Button>
        </>
      ) : (
        <>
          <Presence>
            {state === undefined ? null : (
              <AsyncStatus as="p" live="polite">
                {connectionStates[state]}
              </AsyncStatus>
            )}
          </Presence>
          {pending ? (
            <>
              {blocked && handoff?.hosted_url !== undefined ? (
                <>
                  <p>{connectionCopy.blocked}</p>
                  <a href={handoff?.hosted_url}>{connectionCopy.sameTab}</a>
                </>
              ) : (
                <ol>
                  {connectionCopy.checklist.map((line) => (
                    <li key={line}>{line}</li>
                  ))}
                </ol>
              )}
            </>
          ) : null}
          <Presence>
            {notConnected ? (
              <AsyncStatus as="p" live="polite">
                {connectionCopy.notConnected}
              </AsyncStatus>
            ) : null}
          </Presence>
          {state === 'satisfied' ? null : (
            <div className="public-actions">
              <Button
                disabled={disabled || connectionAction.busy || verifying}
                onClick={() =>
                  void (connectionAction.canReconcile
                    ? connectionAction.reconcile()
                    : connectionAction.run())
                }
              >
                {connectionCopy.connect}
              </Button>
              <Button disabled={disabled || connectionAction.busy || verifying} onClick={verify}>
                {verifying ? connectionCopy.verifying : connectionCopy.verify}
              </Button>
            </div>
          )}
        </>
      )}
      <Presence>
        {error === undefined ? null : (
          <p className="public-error" role="alert">
            {error}
          </p>
        )}
      </Presence>
    </section>
  );
}
