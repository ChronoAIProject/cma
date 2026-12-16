import { SandboxFundingNotice } from '../usage/SandboxFundingNotice';
import type { useSandboxFunding } from '../data/sandboxStanding';
import type { useConnectionGate } from '../connections/useConnectionGate';
import type { AgentSurfaceProps } from './AgentSurfaceProps';
import { AgentInputQueue } from './AgentInputQueue';
import type { agentAttachmentUploader } from './attachmentUpload';
import { Composer } from './Composer';
import type { ComposerProps } from './ComposerProps';
import type { AgentController, AgentResourceState } from './controllerTypes';
import { conversationMedia } from './mediaSources';
import type { messageSubmission } from './messageSubmission';
import { modelCatalogReady } from './modelReadiness';
import type { ownerAgentEnvironment } from './ownerAgentEnvironment';
import type { queuePresentation } from './queuePresentation';
import { SessionSettings, type useSettingsBeforeSend } from './SessionSettings';
import { settingsApplyBlock } from './settingsApplyBlock';
import { turnShowsStop, type TurnStatus } from './turnPresentation';
import { composerUsage } from './usage';
import type { useAgentSuggestions } from './useAgentSuggestions';
import type { useOwnerAgentAccess } from './useOwnerAgentAccess';
import type { visibleDraftJournal } from './visibleDraftJournal';
import timeline from './TurnLayout.module.css';

type ReadyState = Extract<AgentResourceState, { status: 'ready' }>;
type OwnerAccess = ReturnType<typeof useOwnerAgentAccess>;

interface OwnerInputStackProps extends Pick<
  AgentSurfaceProps,
  'agentId' | 'viewerId' | 'user' | 'controller' | 'draft' | 'lifecycleClient'
> {
  readonly ownerFunding: ReturnType<typeof useSandboxFunding>;
  readonly currentSandbox: ReturnType<typeof ownerAgentEnvironment>['currentSandbox'];
  readonly messageQueue: ReturnType<typeof queuePresentation>;
  readonly readOnly: boolean;
  readonly controlReady: boolean;
  readonly verified: OwnerAccess['connection']['verified'];
  readonly draftJournal: ReturnType<typeof visibleDraftJournal>;
  readonly connection: Pick<OwnerAccess['connection'], 'ownerIdentityCurrent' | 'ownerMismatch'>;
  readonly editing: ReturnType<typeof useAgentSuggestions>;
  readonly uploadAttachment: ReturnType<typeof agentAttachmentUploader>;
  readonly detail: ReadyState['detail'];
  readonly suggestions: ReturnType<typeof useAgentSuggestions>['source'];
  readonly ownerAccess: Pick<OwnerAccess, 'ownerMismatch'>;
  readonly keepSettings: boolean;
  readonly registerBeforeSend: ReturnType<typeof useSettingsBeforeSend>['registerBeforeSend'];
  readonly conversation: ReadyState['conversation'];
  readonly accessUncertain: boolean;
  readonly observed: AgentController['progressObservation'];
  readonly state: Pick<ReadyState, 'v2' | 'sandboxEvents'>;
  readonly settingsPending: boolean;
  readonly steeringMode: NonNullable<ComposerProps['steeringMode']>;
  readonly setSteeringMode: NonNullable<ComposerProps['onSteeringModeChange']>;
  readonly source: OwnerAccess['source'];
  readonly status: ReadyState['detail']['status'];
  readonly pausedNotice: ComposerProps['pausedNotice'];
  readonly running: boolean;
  readonly starting: boolean;
  readonly activeRunId: ReadyState['conversation']['activeRunId'];
  readonly conversationTurn: TurnStatus;
  readonly stopDisplay: AgentController['stopRetry'] | AgentController['stopPresentation'];
  readonly inputPending: boolean;
  readonly canReadFiles: boolean;
  readonly firstTextSend: ComposerProps['firstTextSend'];
  readonly inputAvailability: ComposerProps['inputAvailability'];
  readonly connections: Pick<ReturnType<typeof useConnectionGate>, 'pending'>;
  readonly stopping: boolean;
  readonly submitMessage: ReturnType<typeof messageSubmission>;
}

export function OwnerInputStack({
  agentId,
  viewerId,
  user,
  controller,
  draft,
  lifecycleClient,
  ownerFunding,
  currentSandbox,
  messageQueue,
  readOnly,
  controlReady,
  verified,
  draftJournal,
  connection,
  editing,
  uploadAttachment,
  detail,
  suggestions,
  ownerAccess,
  keepSettings,
  registerBeforeSend,
  conversation,
  accessUncertain,
  observed,
  state,
  settingsPending,
  steeringMode,
  setSteeringMode,
  source,
  status,
  pausedNotice,
  running,
  starting,
  activeRunId,
  conversationTurn,
  stopDisplay,
  inputPending,
  canReadFiles,
  firstTextSend,
  inputAvailability,
  connections,
  stopping,
  submitMessage,
}: OwnerInputStackProps) {
  return (
    <div className={`agent-surface__input ${timeline.inputStack}`}>
      <SandboxFundingNotice funding={ownerFunding} paused={currentSandbox?.status === 'paused'} />
      <AgentInputQueue
        controller={controller}
        queue={messageQueue}
        readOnly={readOnly}
        controlReady={controlReady}
        verified={verified !== undefined}
        draftJournal={draftJournal}
        draftIdentityCurrent={connection.ownerIdentityCurrent}
        draftBlocked={draft?.recoveryBlocked}
        onRestore={editing.restore}
        uploadAttachment={uploadAttachment}
        user={user}
      />
      <Composer
        fundingBlocked={ownerFunding?.blocked}
        onRestart={
          readOnly || ownerFunding?.blocked || !detail.restartAvailable
            ? undefined
            : controller.restart
        }
        editorRef={editing.editorRef}
        suggestionScope={suggestions?.id}
        settings={
          ownerAccess.ownerMismatch || connection.ownerMismatch || (readOnly && !keepSettings)
            ? undefined
            : (statusSlot) => (
                <SessionSettings
                  beforeSend={registerBeforeSend}
                  statusSlot={statusSlot}
                  usage={composerUsage(conversation)}
                  key={`settings:${viewerId}:${agentId}`}
                  agentId={agentId}
                  viewerId={viewerId}
                  active={!accessUncertain}
                  runtimeReady={modelCatalogReady(detail, observed, state.sandboxEvents)}
                  applyBlockedBy={settingsApplyBlock(status, running, settingsPending)}
                />
              )
        }
        steeringMode={steeringMode}
        onSteeringModeChange={state.v2 === undefined ? undefined : setSteeringMode}
        draft={draft}
        availableCommands={readOnly ? undefined : conversation.availableCommands}
        key={`composer:${viewerId}:${agentId}`}
        quickMessages={
          source.status === 'ready' && source.value.access !== 'shared'
            ? source.value.trigger?.quick_messages
            : undefined
        }
        status={status}
        pausedNotice={pausedNotice}
        running={running}
        queueWhileRunning={state.v2 !== undefined}
        queueWhileStarting={state.v2 !== undefined}
        starting={starting}
        controlsUnavailable={controller.controlsUnavailable || !controlReady}
        responseControls={
          accessUncertain
            ? 'checking-access'
            : readOnly
              ? 'denied'
              : !controlReady
                ? 'checking'
                : controller.responseControls
        }
        responseStopState={{
          turn: activeRunId,
          request: controller.stopRequest,
          statusInConversation: turnShowsStop(conversationTurn, stopDisplay),
          presentation: stopDisplay,
        }}
        inputCoolingDown={controller.inputCoolingDown}
        requestPending={inputPending}
        acceptedMessage={controller.acceptedMessage}
        acceptedSteeringMessage={controller.acceptedSteeringMessage}
        acceptedInterruptionMessage={controller.acceptedInterruptionMessage}
        uploadAttachment={uploadAttachment}
        attachmentMedia={conversationMedia(agentId, lifecycleClient?.files, canReadFiles)}
        firstTextSend={firstTextSend}
        inputAvailability={inputAvailability}
        busy={
          connections.pending || (controller.pending !== undefined && controller.pending !== 'send')
        }
        stopping={state.v2 === undefined && stopping}
        onSend={(content, accepted, brokerReport) =>
          brokerReport
            ? submitMessage(content, accepted, undefined, undefined, brokerReport)
            : editing.send(submitMessage, content, accepted)
        }
        onStop={controller.interrupt}
      />
    </div>
  );
}
