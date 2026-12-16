import { AsyncStatus } from '../ui/AsyncStatus';
import type { SandboxResourceAvailability } from './sandboxInput';
import type { PrepareComputerReview } from './environment/ComputerRecoveryActions';
import { ComputerScreen } from './environment/ComputerScreen';
import { ComputerLifecycleNotice } from './environment/ComputerLifecycleNotice';
import { screenApplication } from './screenOperations';
import { changedFiles, homeFilePath } from './fileChanges';
import { agentWorkingDirectory } from './files/filePath';
import { useCallback, useEffect, useRef, useState } from 'react';
import type { AgentDetail } from '../api/types';
import { useCmaClient } from '../api/context';
import { useFileSaveAvailability } from '../data/agentFiles/save';
import { useAgentAccess } from '../resources/agentAccess';
import { FileExplorer } from './files/FileExplorer';
import { Tab, TabList, TabPanel, Tabs } from '../ui/Tabs';
import { Button } from '../ui/Button';
import { IconCloseOutline16, IconRefreshOutline14, IconFullscreenOutline16 } from '../ui/icons';
import './files/AgentFiles.css';
import type { ConversationState } from './model';
import { OperationOutput } from './environment/OperationOutput';
import './environment/AgentComputer.css';
import {
  EnvironmentAvailability,
  FileAvailability,
  FeatureAvailability,
  showScreenReconnect,
  useAgentEnvironment,
} from './environment/availability';
import {
  useComputerObservation,
  useConversationReturn,
  type AgentComputerObservation,
} from './environment/observation';
import {
  useComputerFullscreen,
  type ComputerFullscreenFallback,
} from './environment/useComputerFullscreen';
import { normalizePanel } from './useAgentPanel';
import { agentInitialized } from './modelReadiness';

export type AgentPanel = 'files' | 'activity' | 'browser' | undefined;

/** Sibling of the conversation: resizing or switching this panel never remounts a stream. */
export function AgentSidePanel({
  agentId,
  shared,
  sharedAccess,
  accessChecking = false,
  detail,
  panel: requested,
  onClose,
  onAccessChanged,
  beginFileDownload,
  onOpenSandbox,
  historyLoading,
  controlReady,
  conversation,
  onSelect,
  observation,
  viewerId,
  onStopForControl,
  resourceAvailability,
  canManageSandbox = false,
  fullscreenFallback,
  onPrepareComputerReview,
}: {
  readonly canManageSandbox?: boolean;
  readonly onStopForControl?: () => Promise<void>;
  readonly resourceAvailability?: SandboxResourceAvailability;
  readonly agentId: string;
  readonly shared: boolean;
  readonly accessChecking?: boolean;
  readonly sharedAccess?: ReturnType<typeof useAgentAccess>;
  readonly detail?: AgentDetail;
  readonly panel: AgentPanel;
  readonly onClose: () => void;
  readonly onAccessChanged: (downloadMessage?: string) => void;
  readonly beginFileDownload?: () => (message: string) => void;
  readonly onOpenSandbox?: () => void;
  readonly historyLoading?: boolean;
  readonly controlReady?: boolean;
  readonly conversation?: ConversationState;
  readonly onSelect?: (panel: AgentPanel, expected?: AgentPanel) => void;
  readonly observation?: AgentComputerObservation;
  readonly viewerId?: string;
  readonly fullscreenFallback?: ComputerFullscreenFallback;
  readonly onPrepareComputerReview?: PrepareComputerReview;
}) {
  const client = useCmaClient();
  const desktop = !shared && detail?.id === agentId && detail.desktop === true;
  const computerOpen = requested !== undefined;
  const computerRef = useRef<HTMLElement>(null);
  const [connectionRevision, reconnect] = useState(0);
  const fullscreen = useComputerFullscreen(computerRef, fullscreenFallback);
  const { expanded, fullScreen, screenError, exitFullScreen } = fullscreen;
  const [visitedScope, setVisitedScope] = useState<{
    client: typeof client;
    agentId: string;
    subject?: string;
    generation: number;
  }>();
  const subject = viewerId ?? observation?.scope.subject;
  const visited =
    visitedScope?.client === client &&
    visitedScope.agentId === agentId &&
    visitedScope.subject === subject;
  const lifecycleHeld = resourceAvailability !== undefined && resourceAvailability.state !== 'live';
  const runtimeVersion =
    resourceAvailability?.state === 'live' ? resourceAvailability.runtimeVersion : undefined;
  const environment = useAgentEnvironment(
    client.files,
    agentId,
    computerOpen && !lifecycleHeld,
    subject,
    runtimeVersion,
    desktop && onPrepareComputerReview !== undefined,
    observation?.scope.authEpoch,
  );
  const lifecycleNotice = lifecycleHeld ? (
    <ComputerLifecycleNotice
      availability={resourceAvailability}
      onOpenSandbox={!shared && canManageSandbox ? onOpenSandbox : undefined}
    />
  ) : null;
  const features = environment.state.status === 'ready' ? environment.state.value : undefined;
  const readiness =
    detail &&
    (agentInitialized(detail.status, detail.readyAt) ? 'initialized' : detail.sandbox.status);
  const observedReadiness = useRef(readiness);
  const reloadEnvironment = environment.reload;
  useEffect(() => {
    if (observedReadiness.current === readiness) return;
    observedReadiness.current = readiness;
    reloadEnvironment();
  }, [readiness, reloadEnvironment]);
  const currentObservation =
    observation?.scope.client === client &&
    observation.scope.subject === subject &&
    observation.scope.agentId === agentId
      ? observation
      : undefined;
  const observed = useComputerObservation(currentObservation);
  const onReturnToConversation = useConversationReturn(currentObservation);
  const operations = shared ? observed : (conversation ?? observed);
  const workingDirectory = agentWorkingDirectory(
    conversation?.runtimeMetadata?.workingDirectory,
    detail?.id === agentId ? detail : undefined,
  );
  const terminalAvailable = operations?.toolCalls.some((tool) => tool.kind === 'execute') === true;
  const historyLoaded =
    !historyLoading && (conversation !== undefined || observed?.historyLoaded === true);
  const operationsUnavailable = historyLoaded && requested === 'activity' && !terminalAvailable;
  const panel = operationsUnavailable
    ? desktop
      ? 'browser'
      : 'files'
    : normalizePanel(requested, desktop);
  const filesOpen = panel === 'files';
  const [errorPanel, setErrorPanel] = useState(panel);
  if (errorPanel !== panel) {
    setErrorPanel(panel);
    fullscreen.clearScreenError();
  }
  useEffect(() => {
    if (panel !== requested) onSelect?.(panel, requested);
  }, [panel, requested, onSelect]);
  const lastScreen = [...(operations?.toolCalls ?? [])]
    .reverse()
    .map(screenApplication)
    .find(Boolean);
  const controlsReady = controlReady ?? historyLoaded;
  const running =
    operations?.activeRunId !== undefined || (!controlsReady && detail?.status === 'working');
  const ownAccess = useAgentAccess(
    client.resourceViews,
    shared && !sharedAccess && (visited || computerOpen || observation) ? agentId : undefined,
    subject,
  );
  const access = sharedAccess ?? ownAccess;
  const authorized = access.state.status === 'ready' ? access.state.value.access : undefined;
  const reloadAccess = sharedAccess ? undefined : ownAccess.reload;
  const accessChanged = useCallback(
    (downloadMessage?: string) => {
      reloadAccess?.();
      onAccessChanged(downloadMessage);
    },
    [reloadAccess, onAccessChanged],
  );
  const [fileEnvironment, setFileEnvironment] = useState<{
    client: typeof client;
    agentId: string;
    subject?: string;
    runtimeVersion?: string;
    runtime?: { incarnation: string; revision: number };
    listingAllowed?: boolean;
  }>();
  const sameFileAgent =
    fileEnvironment?.client === client &&
    fileEnvironment.agentId === agentId &&
    fileEnvironment.subject === subject;
  const sameFileEnvironment = sameFileAgent && fileEnvironment.runtimeVersion === runtimeVersion;
  const listingAllowed = sameFileEnvironment ? fileEnvironment.listingAllowed : undefined;
  const previousRuntime = sameFileAgent ? fileEnvironment.runtime : undefined;
  const incarnation = features?.runtime_incarnation;
  const runtime =
    incarnation && incarnation !== previousRuntime?.incarnation
      ? { incarnation, revision: previousRuntime ? previousRuntime.revision + 1 : 0 }
      : previousRuntime;
  const environmentReady = environment.state.status === 'ready';
  const environmentAllowsListing = !features || features.files.state === 'available';
  const recheckingEnvironment =
    environment.state.status === 'loading' ||
    (environment.state.status === 'error' && environment.state.transient === true);
  const nextListingAllowed = environmentReady
    ? environmentAllowsListing
    : recheckingEnvironment && listingAllowed;
  if (!sameFileEnvironment || listingAllowed !== nextListingAllowed || runtime !== previousRuntime)
    setFileEnvironment({
      client,
      agentId,
      subject,
      runtimeVersion,
      runtime,
      listingAllowed: nextListingAllowed,
    });
  const hasFileAccess =
    computerOpen &&
    !lifecycleHeld &&
    (!shared || authorized?.capabilities.includes('view_files') === true);
  const mayRead =
    hasFileAccess && (!client.files?.environment || (environmentReady && environmentAllowsListing));
  const preserveListing =
    filesOpen && hasFileAccess && listingAllowed === true && recheckingEnvironment;
  const mayRetain =
    (!shared ||
      authorized?.capabilities.includes('view_files') === true ||
      access.state.status === 'loading' ||
      (access.state.status === 'error' && access.state.transient)) &&
    (!client.files?.environment ||
      environment.state.status === 'loading' ||
      (environment.state.status === 'error' && environment.state.transient) ||
      (environment.state.status === 'ready' && features?.files.state !== 'forbidden'));
  if (filesOpen && mayRead && !visited)
    setVisitedScope({ client, agentId, subject, generation: (visitedScope?.generation ?? 0) + 1 });
  const filesFeature = features?.files;
  const fileAccessWithdrawn =
    filesFeature !== undefined &&
    filesFeature.state !== 'available' &&
    filesFeature.state !== 'temporarily_unavailable';
  const checkingFileWrites =
    filesFeature?.state === 'temporarily_unavailable' ||
    (filesFeature?.state === 'available' &&
      (!filesFeature.writable || filesFeature.reason === 'runtime_not_ready'));
  const mayWrite =
    !checkingFileWrites &&
    (!shared || authorized?.capabilities.includes('operate_agent') === true) &&
    (filesFeature?.writable ?? (!client.files?.environment || environmentReady));
  const checkingSandbox = accessChecking || resourceAvailability?.state === 'checking';
  const saveAccessWithdrawn =
    (lifecycleHeld && !checkingSandbox) ||
    (shared &&
      access.state.status === 'ready' &&
      !authorized?.capabilities.includes('view_files')) ||
    fileAccessWithdrawn ||
    (environment.state.status === 'error' && !environment.state.transient);
  const saveAvailability = saveAccessWithdrawn
    ? 'withdrawn'
    : checkingSandbox ||
        (!!client.files?.environment && recheckingEnvironment) ||
        filesFeature?.state === 'temporarily_unavailable' ||
        filesFeature?.reason === 'runtime_not_ready'
      ? 'checking'
      : !mayWrite && (shared || filesFeature?.state === 'available')
        ? 'write-withdrawn'
        : 'available';
  useFileSaveAvailability(
    {
      client: client.files,
      agentId,
      viewerId: subject,
      shared,
      runtimeVersion,
      incarnation: runtime?.incarnation,
    },
    saveAvailability,
  );
  const fileAvailability = lifecycleNotice ?? (
    <FileAvailability
      shared={shared}
      access={access}
      environment={environment}
      reported={!!client.files?.environment}
      onReturnToConversation={onReturnToConversation}
    />
  );
  return (
    <aside
      ref={computerRef}
      aria-label="Agent computer"
      id="agent-files-panel"
      className="agent-computer"
      data-computer-expanded={expanded || undefined}
      hidden={!computerOpen}
      inert={!computerOpen || undefined}
      onKeyDownCapture={(event) => {
        if (event.key !== 'Escape' || document.fullscreenElement !== computerRef.current) return;
        event.preventDefault();
        event.stopPropagation();
        exitFullScreen();
      }}
    >
      <Tabs<'browser' | 'activity' | 'files'>
        selected={panel ?? null}
        onSelect={(tab) => {
          // The mounted tab list can choose a default while the computer is closed.
          if (computerOpen) onSelect?.(normalizePanel(tab, desktop));
        }}
      >
        <header className="agent-computer__header">
          <h2 className="sr-only">Agent computer</h2>
          <TabList className="agent-computer__tabs" label="Agent computer views">
            {desktop && <Tab id="browser">Screen</Tab>}
            {terminalAvailable || (panel === 'activity' && !historyLoaded) ? (
              <Tab id="activity">Operations</Tab>
            ) : null}
            <Tab id="files">Files</Tab>
          </TabList>
          <div className="agent-computer__actions">
            {panel === 'browser' &&
            !lifecycleHeld &&
            ((!shared && detail?.desktop === true) || showScreenReconnect(features?.browser)) ? (
              <Button
                size="sm"
                icon={<IconRefreshOutline14 />}
                aria-label="Reconnect"
                title="Reconnect"
                onClick={() => {
                  fullscreen.clearScreenError();
                  reconnect((revision) => revision + 1);
                  environment.reload();
                }}
              />
            ) : null}
            {panel === 'browser' || expanded || fullScreen ? (
              <Button
                size="sm"
                icon={<IconFullscreenOutline16 />}
                aria-label={fullscreen.screenSizeLabel}
                title={fullscreen.screenSizeLabel}
                onClick={fullscreen.toggleScreenSize}
              />
            ) : null}
            <Button
              size="sm"
              icon={<IconCloseOutline16 />}
              aria-label="Close computer"
              title="Close computer"
              onClick={() => {
                if (document.fullscreenElement === computerRef.current) exitFullScreen();
                onClose();
              }}
            />
          </div>
        </header>
        {screenError ? <AsyncStatus kind="error" message={screenError} /> : null}
        <TabPanel
          id="files"
          className="agent-computer__page agent-computer__files"
          hidden={!filesOpen}
          keepMounted
        >
          {mayRead && client.files ? (
            <details className="agent-computer__scope">
              <summary>About file access</summary>
              <p>
                Browse authorized files under /home/. Full paths identify their location in the
                Sandbox. Private runtime directories are excluded.
              </p>
            </details>
          ) : null}
          {visited && mayRetain && !mayRead ? fileAvailability : null}
          {visited && mayRetain && client.files ? (
            <FileExplorer
              initialDirectory={homeFilePath(workingDirectory ?? '')}
              navigationMemory={currentObservation?.fileNavigation}
              changes={changedFiles(operations?.toolCalls, workingDirectory)}
              key={`${agentId}:${shared}:${subject}:${currentObservation?.scope.authEpoch}:${visitedScope?.generation}:${runtime?.revision ?? 0}`}
              panel
              embedded
              active={mayRead}
              filesVisible={filesOpen}
              retainSaveEditor={!saveAccessWithdrawn}
              shared={shared}
              runtimeVersion={runtimeVersion}
              incarnation={runtime?.incarnation}
              preserveListing={preserveListing}
              client={client.files}
              agentId={agentId}
              viewerId={subject}
              readOnly={!mayWrite}
              renameEnabled={features?.file_rename === true}
              onClose={onClose}
              onAccessChanged={accessChanged}
              beginDownload={shared && computerOpen ? beginFileDownload : undefined}
            />
          ) : filesOpen ? (
            <aside className="agent-files-panel" aria-label="Agent files">
              <header className="agent-files-panel__header">
                <h2>Files</h2>
                <Button size="sm" onClick={onClose}>
                  Close files
                </Button>
              </header>
              <div className="agent-files-panel__body">{fileAvailability}</div>
            </aside>
          ) : null}
        </TabPanel>
        <TabPanel
          id="activity"
          className="agent-computer__page agent-computer__output"
          hidden={panel !== 'activity'}
          keepMounted
        >
          {shared && authorized?.capabilities.includes('view_history') !== true ? (
            <>
              <AsyncStatus
                kind={access.state.status === 'ready' ? 'empty' : access.state.status}
                message={
                  access.state.status === 'loading'
                    ? 'Checking operation output access…'
                    : access.state.status === 'error'
                      ? 'Operation output access could not be checked. Try again.'
                      : 'Operation output access is not permitted.'
                }
              />
              {access.state.status === 'error' ? (
                <Button size="sm" onClick={access.reload}>
                  Check output access again
                </Button>
              ) : null}
            </>
          ) : !lifecycleHeld && features && features.operation_output.state !== 'available' ? (
            <FeatureAvailability name="Operation output" feature={features.operation_output} />
          ) : !lifecycleHeld &&
            client.files?.environment &&
            environment.state.status !== 'ready' ? (
            <EnvironmentAvailability subject="operation" environment={environment} />
          ) : (
            <OperationOutput
              toolCalls={historyLoaded || terminalAvailable ? operations?.toolCalls : undefined}
              activeRunId={running ? operations?.activeRunId : undefined}
              active={panel === 'activity'}
              observation={observation}
              workingDirectory={workingDirectory}
            />
          )}
        </TabPanel>
        {desktop && (
          <TabPanel
            id="browser"
            className="agent-computer__page agent-computer__screen"
            hidden={panel !== 'browser'}
            keepMounted
          >
            {lifecycleNotice}
            <ComputerScreen
              onPrepareComputerReview={onPrepareComputerReview}
              authEpoch={currentObservation?.scope.authEpoch}
              onReturnToConversation={onReturnToConversation}
              agentId={agentId}
              detail={detail}
              shared={shared}
              active={panel === 'browser'}
              environment={environment}
              lifecycleHeld={lifecycleHeld}
              runtimeVersion={
                resourceAvailability?.state === 'live'
                  ? resourceAvailability.runtimeVersion
                  : undefined
              }
              subject={subject}
              lastScreen={lastScreen}
              connectionRevision={connectionRevision}
              running={running}
              runId={operations?.activeRunId}
              controlsReady={controlsReady}
              mayViewHistory={!shared || authorized?.capabilities.includes('view_history') === true}
              onStopForControl={onStopForControl}
              onClose={onClose}
            />
          </TabPanel>
        )}
      </Tabs>
    </aside>
  );
}
