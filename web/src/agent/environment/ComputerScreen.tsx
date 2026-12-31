import { AsyncStatus } from '../../ui/AsyncStatus';
import type { AgentDetail } from '../../api/types';
import { useCmaClient } from '../../api/context';
import { detailReadSource } from '../../api/detailReads';
import { useTaskExperience } from '../../taskExperience';
import { Button } from '../../ui/Button';
import { DesktopPanel } from '../DesktopPanel';
import type { StopState } from '../live';
import type { StopRequestResult } from '../useStopCommands';
import { desktopRuntimeReady } from '../DesktopWorkspace';
import { BrowserPanel } from './BrowserPanel';
import { ComputerRecoveryActions, type PrepareComputerReview } from './ComputerRecoveryActions';
import {
  EnvironmentAvailability,
  FeatureAvailability,
  type useAgentEnvironment,
} from './availability';

export function ComputerScreen({
  agentId,
  detail,
  shared,
  active,
  environment,
  lifecycleHeld,
  runtimeVersion,
  subject,
  lastScreen,
  connectionRevision,
  running,
  runId,
  controlsReady,
  mayViewHistory,
  onStopForControl,
  stop,
  onClose,
  onReturnToConversation,
  onPrepareComputerReview,
  authEpoch,
}: {
  readonly onReturnToConversation?: () => void;
  readonly onPrepareComputerReview?: PrepareComputerReview;
  readonly authEpoch?: number;
  readonly agentId: string;
  readonly detail?: AgentDetail;
  readonly shared: boolean;
  readonly active: boolean;
  readonly environment: ReturnType<typeof useAgentEnvironment>;
  readonly lifecycleHeld: boolean;
  readonly runtimeVersion?: string;
  readonly subject?: string;
  readonly lastScreen?: string;
  readonly connectionRevision: number;
  readonly running: boolean;
  readonly runId?: string;
  readonly controlsReady: boolean;
  readonly mayViewHistory: boolean;
  readonly onStopForControl?: () => Promise<StopRequestResult>;
  readonly stop?: StopState;
  readonly onClose: () => void;
}) {
  const client = useCmaClient();
  const policy = useTaskExperience(client, active ? subject : undefined);
  const features = environment.state.status === 'ready' ? environment.state.value : undefined;
  const plan = features?.recovery;
  const recovery =
    plan &&
    features?.agent_id === agentId &&
    plan.agent_id === agentId &&
    plan.runtime_incarnation === features.runtime_incarnation &&
    plan.permission_revision === features.policy_revision
      ? plan
      : undefined;
  const machineAvailable = !shared && detail?.desktop === true;
  const browserReady =
    features?.browser.state === 'available' &&
    Boolean(features.runtime_incarnation && client.browser && (!shared || mayViewHistory));
  const showDesktop = machineAvailable && !(lastScreen === 'Browser' && browserReady);
  const showBrowser = browserReady && !showDesktop;
  const showRecovery = active && !shared && !lifecycleHeld && recovery && !showDesktop;
  const browserControl =
    !shared &&
    features?.control.state === 'available' &&
    features.control.writable &&
    (!recovery || recovery.actions.some((action) => action.kind === 'take_control'))
      ? client.browserControl
      : undefined;
  if (lifecycleHeld && !machineAvailable) return null;
  return (
    <>
      <>
        {showDesktop ? (
          active ? (
            <DesktopPanel
              key={agentId}
              reconnectRevision={connectionRevision}
              agentId={agentId}
              application="Desktop"
              runtimeReady={!lifecycleHeld && desktopRuntimeReady(detail)}
              runtimeVersion={runtimeVersion}
              hidden={lifecycleHeld}
              running={running}
              runId={runId}
              onStop={onStopForControl}
              stop={stop}
              controlUnavailable={!controlsReady}
              preparation={{ context: detailReadSource(client), owner: subject }}
              onClose={onClose}
              onReturnToConversation={onReturnToConversation}
              embedded
            />
          ) : null
        ) : showBrowser && features?.runtime_incarnation && client.browser ? (
          <BrowserPanel
            key={`${agentId}:${features.runtime_incarnation}:${features.policy_revision}:${subject}:${connectionRevision}`}
            client={client.browser}
            controlAccountId={subject}
            controlClient={browserControl}
            agentId={agentId}
            incarnation={features.runtime_incarnation}
            active={active}
            running={running}
            controlAdmission={policy.browser_takeover}
            onReload={environment.reload}
          />
        ) : showRecovery ? null : features ? (
          <FeatureAvailability
            name="Browser"
            feature={features.browser}
            onRetry={environment.reload}
            policyDisabled={policy.confirmed && !policy.desktop_enable}
            onReturnToConversation={onReturnToConversation}
          />
        ) : !client.files?.environment ? (
          <AsyncStatus kind="empty" message="Environment capabilities not reported." />
        ) : (
          <EnvironmentAvailability subject="screen" environment={environment} />
        )}
      </>

      {showRecovery && (
        <ComputerRecoveryActions
          key={JSON.stringify([subject, authEpoch, agentId, recovery.binding])}
          plan={recovery}
          browserMounted={showBrowser}
          controlAvailable={Boolean(browserControl && subject && policy.browser_takeover)}
          files={client.files}
          refreshing={environment.refreshing}
          onCheckAgain={environment.reload}
          onPrepare={onPrepareComputerReview}
          onReturn={onReturnToConversation}
        />
      )}
      {!lifecycleHeld && showDesktop && environment.state.status === 'error' ? (
        <Button size="sm" onClick={environment.reload}>
          Check environment again
        </Button>
      ) : null}
    </>
  );
}
