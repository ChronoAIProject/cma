import { ComputerRecoveryPanel } from './environment/ComputerRecoveryPanel';
import { Modal } from '../ui/Modal';
import { AsyncStatus } from '../ui/AsyncStatus';
import { useEffect, useRef, useState } from 'react';
import { Button } from '../ui/Button';
import { IconCloseOutline16 } from '../ui/icons';
import { StateDot } from '../ui/StateDot';
import { DesktopFeedback, useDesktopNotice } from './DesktopFeedback';
import { DesktopLocalTime } from './DesktopLocalTime';
import { useDesktopConnection } from './useDesktopConnection';
import type { DesktopPreparationScope } from './desktopPreparation';
import { stopView, type StopState } from './live';
import type { StopRequestResult } from './useStopCommands';
import { stopUnconfirmedNotice } from './transport/stopOutcome';
import './DesktopPanel.css';

/**
 * Whether the Agent may still stop for a takeover that was answered. If not, `error` says why.
 * There is no default, so a new phase does not compile before somebody decides.
 */
function takeoverProgress(stop: StopState): {
  readonly stopping: boolean;
  readonly error?: string;
} {
  switch (stop.phase) {
    case 'sending':
    case 'checking':
    case 'retrying':
    case 'stopping':
      return { stopping: true };
    case 'needs_recovery':
      return { stopping: false, error: stopUnconfirmedNotice(stop.retryAt) };
    // The message that carried the Stop did not arrive. It has its own notice in the conversation.
    case 'ready':
    case 'failed':
      return { stopping: false, error: stopView({ phase: 'failed' }).text };
    case 'unavailable':
      switch (stop.reason) {
        // The turn is over, or the Stop is hidden only until the check has ended.
        case 'idle':
        case 'checking':
        case 'checking-access':
          return { stopping: true };
        case 'check-failed':
        case 'inactive':
        case 'unsupported':
        case 'unbound':
        case 'denied':
          return { stopping: false, error: stopView(stop).text };
      }
  }
}

export function DesktopPanel({
  agentId,
  runtimeReady,
  runtimeVersion,
  running,
  onClose,
  onReturnToConversation,
  preparation,
  embedded = false,
  hidden = false,
  application = 'Desktop',
  onStop,
  stop,
  runId,
  controlUnavailable = false,
  reconnectRevision = 0,
}: {
  readonly reconnectRevision?: number;
  readonly onStop?: () => Promise<StopRequestResult>;
  readonly stop?: StopState;
  readonly runId?: string;
  readonly controlUnavailable?: boolean;
  readonly agentId: string;
  readonly runtimeReady: boolean;
  readonly runtimeVersion?: string;
  readonly running: boolean;
  readonly onClose: () => void;
  readonly onReturnToConversation?: () => void;
  readonly preparation?: DesktopPreparationScope;
  readonly embedded?: boolean;
  readonly hidden?: boolean;
  readonly application?: string;
}) {
  const panel = useRef<HTMLElement>(null);
  const [fullScreen, setFullScreen] = useState(false);
  const [fullScreenError, setFullScreenError] = useState<string>();
  const [attempt, setAttempt] = useState(0);
  const [control, setControl] = useState(false);
  /** The wish to take control. How far the Stop got is in `stop`. */
  const [takeover, setTakeover] = useState<{
    readonly run?: string;
    readonly step: 'confirm' | 'requested' | 'answered' | 'over' | 'failed';
    readonly error?: string;
  }>();
  const [takeoverError, setTakeoverError] = useState<string>();
  const {
    screen,
    phase,
    error,
    stop: disconnected,
  } = useDesktopConnection(
    agentId,
    attempt + reconnectRevision,
    control && !running && !controlUnavailable,
    runtimeReady,
    preparation,
    runtimeVersion,
  );
  const ready = phase === 'ready';
  const [previousGate, setPreviousGate] = useState({ running, ready, controlUnavailable });
  if (
    running !== previousGate.running ||
    ready !== previousGate.ready ||
    controlUnavailable !== previousGate.controlUnavailable
  ) {
    if ((running && !previousGate.running) || !ready || controlUnavailable) {
      setControl(false);
      if (!ready || controlUnavailable || (running && !previousGate.running)) {
        setTakeover(undefined);
      }
    }
    setPreviousGate({ running, ready, controlUnavailable });
    // A completed turn or reconnected stream never silently restores input.
  }
  const answered = takeover?.step === 'answered' || takeover?.step === 'over';
  const requested = answered || takeover?.step === 'requested';
  // The dialog waits only for the answer. After it, the panel says what happens.
  const stoppingAgent = takeover?.step === 'requested' && stop?.phase !== 'stopping';
  const awaitingEnd = requested && !stoppingAgent;
  const progress = takeover?.step === 'answered' && stop ? takeoverProgress(stop) : undefined;
  // A Stop that succeeds later was not pressed here, so it does not hand over control.
  if (progress?.stopping === false)
    setTakeover({ ...takeover, step: 'failed', error: progress.error });
  if (answered && !running && ready && !controlUnavailable) {
    setControl(true);
    setTakeover(undefined);
  }
  if (takeover && running && takeover.run !== runId) {
    setTakeover(undefined);
    setTakeoverError('A new Agent turn started. Take control again when you are ready.');
  }
  const confirmTakeover = async () => {
    if (!onStop || takeover?.step !== 'confirm') return;
    const request = { run: runId, step: 'requested' } as const;
    setTakeoverError(undefined);
    setTakeover(request);
    try {
      const step = (await onStop()) === 'over' ? 'over' : 'answered';
      setTakeover((current) => (current === request ? { ...request, step } : current));
    } catch (cause) {
      const error =
        cause instanceof Error
          ? cause.message
          : 'The Agent could not be stopped. Control was not granted.';
      setTakeover((current) =>
        current === request ? { ...request, step: 'failed', error } : current,
      );
    }
  };
  const controller = control ? 'user' : running ? 'agent' : 'view';
  const notice = useDesktopNotice(phase, controller);
  useEffect(() => {
    const changed = () => setFullScreen(document.fullscreenElement === panel.current);
    document.addEventListener('fullscreenchange', changed);
    return () => document.removeEventListener('fullscreenchange', changed);
  }, []);
  return (
    <section
      ref={panel}
      hidden={hidden}
      inert={hidden || undefined}
      id="machine-desktop"
      className="agent-desktop"
      aria-label="Machine desktop"
      data-controller={ready ? controller : undefined}
      data-embedded={embedded || undefined}
    >
      <header className="agent-desktop__header">
        <div>
          {embedded && ready ? (
            <AsyncStatus as="p" className="workspace-control-status" live="polite">
              <span
                className={`workspace-control-dot${running && !control ? ' workspace-control-dot--running' : ''}`}
                aria-hidden="true"
              />
              {control
                ? 'You are in control'
                : running
                  ? `Agent is in control · Working in ${application}`
                  : 'Agent paused · Desktop is idle'}
            </AsyncStatus>
          ) : (
            <>
              <div className="agent-desktop__title">
                <h2>{embedded ? 'Shared desktop' : 'Machine desktop'}</h2>
                <span className="agent-desktop__control-label">
                  <StateDot
                    state={phase === 'error' ? 'error' : !ready || running ? 'ongoing' : 'neutral'}
                  />
                  {ready
                    ? running
                      ? 'Agent working'
                      : control
                        ? 'You control'
                        : 'Watching'
                    : phase === 'error'
                      ? disconnected === 'exhausted'
                        ? 'Disconnected'
                        : 'Unavailable'
                      : phase === 'waiting'
                        ? 'Waiting'
                        : phase === 'recovering'
                          ? 'Reconnecting…'
                          : 'Connecting'}
                </span>
              </div>
              <AsyncStatus as="p" live="polite">
                {phase === 'waiting'
                  ? 'Waiting for your machine to be ready…'
                  : phase === 'connecting'
                    ? 'Connecting to your machine…'
                    : phase === 'recovering'
                      ? `Reconnecting…${error ? ` ${error}` : ''}`
                      : phase === 'loading'
                        ? 'Loading the desktop screen…'
                        : phase === 'error'
                          ? error
                          : 'Connected'}
                {ready &&
                  (running
                    ? ' · Agent is working. Watch its actions here.'
                    : control
                      ? ' · You are controlling the desktop.'
                      : ' · Ask the Agent to use this desktop, or take control.')}
              </AsyncStatus>
            </>
          )}
          {!hidden ? <DesktopLocalTime /> : null}
          {fullScreenError ? (
            <AsyncStatus as="p" live="polite">
              {fullScreenError}
            </AsyncStatus>
          ) : null}
        </div>
        <div className="agent-desktop__actions">
          <Button
            size="sm"
            variant="primary"
            placement="workspace-take-control"
            disabled={!ready || controlUnavailable || requested}
            title={
              controlUnavailable ? 'Checking Agent activity before taking control.' : undefined
            }
            onClick={() => {
              setTakeoverError(undefined);
              if (!control && running) {
                setTakeover({ run: runId, step: 'confirm' });
                return;
              }
              setTakeover(undefined);
              const next = !control;
              setControl(next);
            }}
          >
            {control ? 'Return to Agent' : embedded ? 'Take control' : 'Control desktop'}
          </Button>
          {!embedded ? (
            <>
              <Button
                size="sm"
                disabled={!runtimeReady}
                onClick={() => {
                  setControl(false);
                  setAttempt(attempt + 1);
                }}
              >
                Reconnect
              </Button>
              <Button
                size="sm"
                onClick={() => {
                  setFullScreenError(undefined);
                  const request = fullScreen
                    ? document.exitFullscreen?.()
                    : panel.current?.requestFullscreen?.();
                  void request?.catch(() =>
                    setFullScreenError('Full screen is unavailable in this browser.'),
                  );
                }}
              >
                {fullScreen ? 'Exit full screen' : 'Full screen'}
              </Button>
            </>
          ) : null}
          {!embedded ? (
            <Button
              size="sm"
              icon={<IconCloseOutline16 />}
              aria-label="Close machine desktop"
              onClick={onClose}
            />
          ) : null}
        </div>
      </header>
      {takeoverError || takeover?.error ? (
        <p role="alert">{takeoverError ?? takeover?.error}</p>
      ) : null}
      {awaitingEnd ? (
        <p role="status">
          {takeover.step === 'over'
            ? 'The Agent’s turn has ended. Waiting for its final update…'
            : 'Waiting for the Agent to stop…'}
        </p>
      ) : null}
      <Modal
        open={takeover?.step === 'confirm' || stoppingAgent}
        title="Take control"
        description="Taking control stops the Agent's current turn"
        dismissible={!stoppingAgent}
        onClose={() => {
          setTakeover(undefined);
        }}
      >
        <Button
          disabled={stoppingAgent}
          onClick={() => {
            setTakeover(undefined);
          }}
        >
          Cancel
        </Button>
        <Button
          variant="primary"
          disabled={!onStop || stoppingAgent}
          onClick={() => void confirmTakeover()}
        >
          {stoppingAgent ? 'Stopping Agent…' : 'Stop Agent and take control'}
        </Button>
        {!onStop ? <p role="status">Stopping this Agent is unavailable with this access.</p> : null}
      </Modal>
      <div
        className="agent-desktop__viewport"
        data-recovery={phase === 'error' || undefined}
        aria-busy={!ready && phase !== 'error'}
      >
        <div
          ref={screen}
          className="agent-desktop__frame"
          data-ready={ready || undefined}
          aria-label="Linux desktop screen"
        />
        {phase === 'error' ? (
          <ComputerRecoveryPanel
            stop={disconnected}
            error={error}
            reconnectDisabled={!runtimeReady}
            onReturnToConversation={onReturnToConversation}
            onReconnect={() => {
              setControl(false);
              setAttempt(attempt + 1);
            }}
          />
        ) : (
          <DesktopFeedback phase={phase} error={error} notice={notice} />
        )}
      </div>
    </section>
  );
}
