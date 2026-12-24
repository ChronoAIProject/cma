import pageStyles from './SandboxPage.module.css';
import { useCallback, useRef, useState, type ReactNode, type Ref } from 'react';
import { agentDisplayTitle } from '../agent/presentation';
import type { ObserveSkillSummary, SkillSummary } from '../agent/SkillsSettings';
import type { CmaWebClient } from '../api/client';
import type { SandboxDetail } from '../api/types';
import type { AppRoute } from '../routing/routes';
import type { TreeAction, TreePermissions } from '../shell/Tree';
import { LifecycleProgress } from './LifecycleProgress';
import { SandboxAccess } from './SandboxAccess';
import { SandboxActivity } from './SandboxActivity';
import { SandboxMachine } from './SandboxMachine';
import { SandboxOverview } from './SandboxOverview';
import { SandboxInterruptionHistory } from './SandboxRecoveryNotice';
import { SandboxTabs } from './SandboxTabs';
import { SandboxWorkspaces } from './SandboxWorkspaces';
import { sandboxCheckpointCaptureHeld } from './lifecycle';
import { sandboxHasParkedRuntimeUpdate } from './parkedRuntimeUpdate';
import type { SandboxTab } from './sandboxTabRoute';
import { environmentName, missingWorkspaceDetails } from './environmentDisplay';
import { useSandboxContents } from './useSandboxContents';

function sandboxQuiet(sandbox: SandboxDetail): boolean {
  return (
    sandbox.status === 'active' &&
    sandbox.lifecycle?.operation === undefined &&
    !sandboxCheckpointCaptureHeld(sandbox) &&
    !sandboxHasParkedRuntimeUpdate(sandbox)
  );
}

export function SandboxSections({
  client,
  sandbox,
  owner,
  observedAt,
  permissions,
  busy,
  stale,
  readEnabled,
  createReason,
  runtime,
  selected,
  progressRef,
  workspacesRef,
  onSelect,
  onWorkspaceCreated,
  onAction,
  onNavigate,
  onAlwaysOnChange,
}: {
  readonly client: CmaWebClient;
  readonly sandbox: SandboxDetail;
  readonly owner?: string;
  readonly observedAt: string;
  readonly permissions: TreePermissions;
  readonly busy: boolean;
  readonly stale: boolean;
  readonly readEnabled: boolean;
  readonly createReason?: string;
  readonly runtime?: ReactNode;
  readonly selected: SandboxTab;
  readonly progressRef?: (element: HTMLElement | null) => void;
  readonly workspacesRef?: Ref<HTMLHeadingElement>;
  readonly onSelect: (tab: SandboxTab) => void;
  readonly onWorkspaceCreated: () => void;
  readonly onAction: (action: TreeAction) => void;
  readonly onNavigate: (route: AppRoute) => void;
  readonly onAlwaysOnChange?: (alwaysOn: boolean) => Promise<void>;
}) {
  const {
    settings,
    settingsLoaded,
    contents: observed,
    retry,
  } = useSandboxContents({
    client,
    sandbox,
    readEnabled,
  });
  // Retained details can outlive a Workspace link in the current Sandbox summary.
  const workspaceIds = new Set(
    sandbox.workspaces.filter(({ status }) => status !== 'removed').map(({ id }) => id),
  );
  const workspaces = observed?.workspaces.filter(({ id }) => workspaceIds.has(id)) ?? [];
  const taskRows = workspaces.flatMap(({ agents }) => agents);
  const liveTaskIds = new Set(
    taskRows.flatMap(({ id, status }) => (status === 'deleted' ? [] : [id])),
  );
  const contents = observed && {
    ...observed,
    workspaces,
    agents: observed.agents.filter(({ id, status }) => liveTaskIds.has(id) && status !== 'deleted'),
  };
  const quiet = sandboxQuiet(sandbox);
  const toolsOwner = readEnabled ? owner : undefined;
  const hasToolTarget = Boolean(toolsOwner && contents?.agents.length);
  const [historyOpen, setHistoryOpen] = useState(false);
  const openToolPickerRef = useRef<() => void>(null);
  const [skillsByAgent, setSkillsByAgent] = useState(() => new Map<string, SkillSummary>());
  // A partial Agent read cannot confirm the Environment's full skill list.
  const skillSummaries =
    !toolsOwner || contents?.failed
      ? undefined
      : contents &&
          contents.agents.length === liveTaskIds.size &&
          missingWorkspaceDetails(sandbox, contents.workspaces).length === 0
        ? contents.agents.map(({ id }) => skillsByAgent.get(id))
        : [undefined];
  const observeSkillSummary = useCallback<ObserveSkillSummary>((id, summary) => {
    setSkillsByAgent((current) => {
      if (current.get(id) === summary) return current;
      const next = new Map(current);
      if (summary === undefined) next.delete(id);
      else next.set(id, summary);
      return next;
    });
  }, []);
  const openToolPicker = () => {
    openToolPickerRef.current?.();
    onSelect('tools');
  };
  const agentNames = new Map(
    taskRows.map(
      (agent) => [agent.id, environmentName(agentDisplayTitle(agent), agent.id, 'Task')] as const,
    ),
  );
  return (
    <SandboxTabs
      label="Environment sections"
      selected={selected}
      onSelect={onSelect}
      tabs={[
        {
          id: 'overview',
          label: 'Overview',
          content: (
            <>
              <SandboxOverview
                sandbox={sandbox}
                contents={contents}
                active={selected === 'overview'}
                skillSummaries={skillSummaries}
                permissions={permissions}
                createReason={createReason}
                onAction={onAction}
                onRetry={retry}
                onSelect={onSelect}
                showAddTool={Boolean(toolsOwner)}
                onAddTools={hasToolTarget ? openToolPicker : undefined}
                onNavigate={onNavigate}
              />
              {!quiet ? (
                <LifecycleProgress
                  client={client}
                  sandbox={sandbox}
                  agentNames={agentNames}
                  observedAt={observedAt}
                  stale={stale}
                  summaryRef={progressRef}
                  browseHistory
                />
              ) : (
                <details
                  className={pageStyles['sandbox-runtime-details']}
                  onToggle={(event) => setHistoryOpen(event.currentTarget.open)}
                >
                  <summary id="progress" ref={progressRef}>
                    Progress and history
                  </summary>
                  <p>No environment operation is in progress.</p>
                  {historyOpen ? (
                    <SandboxActivity
                      client={client}
                      sandboxId={sandbox.id}
                      agentNames={agentNames}
                      settled
                      browseHistory
                    />
                  ) : null}
                </details>
              )}
              <SandboxInterruptionHistory sandbox={sandbox} />
            </>
          ),
        },
        {
          id: 'tools',
          label: 'Tools & Skills',
          content: (
            <SandboxAccess
              sandbox={sandbox}
              contents={contents}
              owner={toolsOwner}
              active={selected === 'tools'}
              readSkills={selected === 'overview' || selected === 'tools'}
              onSkillSummary={observeSkillSummary}
              openToolPickerRef={openToolPickerRef}
              busy={busy}
              onRetry={retry}
            />
          ),
        },
        {
          id: 'machine',
          label: 'Machine',
          lazy: true,
          content: (
            <SandboxMachine
              sandbox={sandbox}
              contents={contents}
              settings={settings}
              settingsLoaded={settingsLoaded}
              runtime={runtime}
              visible={selected === 'machine'}
              busy={busy}
              stale={stale}
              onRetry={retry}
              onAlwaysOnChange={onAlwaysOnChange}
              directories={
                <SandboxWorkspaces
                  sandbox={sandbox}
                  contents={contents}
                  permissions={permissions}
                  createReason={createReason}
                  onRetry={retry}
                  onWorkspaceCreated={onWorkspaceCreated}
                  onAction={onAction}
                  onNavigate={onNavigate}
                  headingRef={workspacesRef}
                />
              }
            />
          ),
        },
      ]}
    />
  );
}
