import { useEffect, useState } from 'react';
import type {
  AgentBrowserClient,
  AgentBrowserControlClient,
  BrowserObservation,
} from '@cma/client';
import { useBrowserObservation } from '../../data/agentDetails/browserObservation';
import { useCommand } from '../../data/command';
import { resourceScopeId } from '../../data/resourceQuery';
import { AsyncStatus } from '../../ui/AsyncStatus';
import { Button } from '../../ui/Button';
import { BrowserControl } from './BrowserControl';

type Frame = NonNullable<BrowserObservation['frame']>;

export function BrowserPanel({
  client,
  controlClient,
  controlAccountId,
  agentId,
  incarnation,
  active,
  running = false,
  controlAdmission = false,
  onReload,
}: {
  readonly client: AgentBrowserClient;
  readonly controlClient?: AgentBrowserControlClient;
  readonly controlAccountId?: string;
  readonly agentId: string;
  readonly incarnation: string;
  readonly active: boolean;
  readonly running?: boolean;
  readonly controlAdmission?: boolean;
  readonly onReload: () => void;
}) {
  const current = useBrowserObservation(client, agentId, incarnation, active, controlAccountId);
  const [decoded, setDecoded] = useState<{ frame: Frame; scope: string }>();
  const [failedFrameKey, setFailedFrameKey] = useState<string>();
  const [clock, setClock] = useState(Date.now);
  const frame = current?.frame;
  const frameScope = current?.frameScope;
  const frameKey = frame ? `${frameScope}:${frame.sequence}` : undefined;
  const retained = frame && decoded?.scope === frameScope ? decoded?.frame : undefined;
  if (decoded && !retained) setDecoded(undefined);
  const capturedAt = retained ? Date.parse(retained.captured_at) : undefined;
  useEffect(() => {
    if (capturedAt === undefined) return;
    const timer = setTimeout(
      () => setClock(Date.now()),
      Math.max(0, capturedAt + 3000 - Date.now()),
    );
    return () => clearTimeout(timer);
  }, [capturedAt]);
  const fresh = capturedAt !== undefined && capturedAt <= clock + 1000 && clock - capturedAt < 3000;
  const live = current?.state === 'live' && fresh;
  const message = live
    ? 'Live'
    : frame
      ? current.state === 'live' && !retained && failedFrameKey !== frameKey
        ? 'Waiting for a browser frame…'
        : 'Last frame · Reconnecting…'
      : {
          loading: 'Loading Agent browser…',
          ready: 'Waiting for a browser frame…',
          live: 'Loading Agent browser…',
          paused:
            'No live screen is available right now. You can continue reading this conversation.',
          background_paused: 'Live view pauses while this tab is in the background.',
          disconnected: 'Browser disconnected. Reconnecting…',
          forbidden: 'Browser access is not permitted.',
          unsupported: 'Live screen is not supported by this environment.',
          not_enabled: 'Live screen is not enabled for this environment.',
        }[current?.state ?? 'loading'];
  const hasControl = !!(controlClient && controlAccountId && current?.contextId);
  const picture =
    frame && frameScope ? (
      <figure aria-label={live ? 'Live browser page' : 'Last browser frame'}>
        {(retained && retained !== frame ? [retained, frame] : [frame]).map((image) => {
          // Keep the decoded image visible until the replacement can take its place.
          const hidden = !!retained && image !== retained;
          return (
            <img
              key={`${frameScope}:${image.sequence}`}
              src={`data:image/jpeg;base64,${image.data}`}
              alt={hidden ? '' : 'Agent browser page'}
              hidden={hidden}
              width={1280}
              height={720}
              onLoad={() => {
                if (image !== frame) return;
                setClock(Date.now());
                setDecoded({ frame: image, scope: frameScope });
              }}
              onError={() => {
                if (image === frame) setFailedFrameKey(frameKey);
              }}
            />
          );
        })}
      </figure>
    ) : null;
  return (
    <section className="agent-browser" aria-label="Browser observation">
      {!live && !hasControl ? <AsyncStatus kind="refresh" message={message} /> : null}
      {controlClient && controlAccountId && current?.contextId ? (
        <BrowserControl
          key={current.contextId}
          client={controlClient}
          accountId={controlAccountId}
          agentId={agentId}
          incarnation={incarnation}
          contextId={current.contextId}
          active={live && frame === retained && active}
          running={running}
          admissionAllowed={controlAdmission}
          observationMessage={live ? undefined : message}
        >
          <div className="agent-browser__address" aria-label="Browser location">
            ◎ {current?.address?.replace(/^https?:\/\//, '') ?? current?.location}
          </div>
          {picture}
        </BrowserControl>
      ) : (
        <>
          {live ? (
            <div className="agent-browser__control">
              <p className="workspace-control-status">
                <span
                  className={`workspace-control-dot${running ? ' workspace-control-dot--running' : ''}`}
                  aria-hidden="true"
                />
                <AsyncStatus
                  as="span"
                  kind="complete"
                  message={
                    running ? 'Agent is in control · Working in Browser' : 'Live screen · View only'
                  }
                />
              </p>
              <Button
                size="sm"
                variant="primary"
                placement="workspace-take-control"
                disabled
                title="Control is unavailable with this access."
              >
                Take control
              </Button>
            </div>
          ) : null}
          <div className="agent-browser__address" aria-label="Browser location">
            ◎ {current?.address?.replace(/^https?:\/\//, '') ?? current?.location}
          </div>
          {picture}
        </>
      )}
      {['disconnected', 'forbidden', 'paused'].includes(current?.state ?? '') ? (
        <Button size="sm" onClick={onReload}>
          {current?.state === 'paused' ? 'Check again' : 'Check browser access again'}
        </Button>
      ) : null}
    </section>
  );
}

interface EnableBrowserProps {
  readonly client: AgentBrowserClient;
  readonly agentId: string;
  readonly incarnation: string;
  readonly onEnabled: () => void;
}

export function EnableBrowser(props: EnableBrowserProps) {
  return (
    <EnableBrowserAction
      key={JSON.stringify([resourceScopeId(props.client), props.agentId, props.incarnation])}
      {...props}
    />
  );
}

function EnableBrowserAction({ client, agentId, incarnation, onEnabled }: EnableBrowserProps) {
  const [error, setError] = useState(false);
  const { run, isPending } = useCommand({
    send: (_: undefined, { signal }) => client.configure(agentId, incarnation, true, { signal }),
  });
  const enable = async () => {
    if (isPending) return;
    setError(false);
    try {
      await run(undefined);
      onEnabled();
    } catch (cause) {
      if (!(cause instanceof DOMException && cause.name === 'AbortError')) setError(true);
    }
  };
  return (
    <>
      <Button size="sm" disabled={isPending} onClick={() => void enable()}>
        {isPending ? 'Starting browser…' : 'Enable browser'}
      </Button>
      {error ? <p role="alert">Browser could not be enabled. Try again.</p> : null}
    </>
  );
}
