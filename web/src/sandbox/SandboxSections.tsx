import { useState, type ReactNode, type Ref } from 'react';
import { agentDisplayTitle } from '../agent/presentation';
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
import { useSandboxContents } from './useSandboxContents';

export function sandboxQuiet(sandbox: SandboxDetail): boolean {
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
  readonly onAction: (action: TreeAction) => void;
  readonly onNavigate: (route: AppRoute) => void;
  readonly onAlwaysOnChange?: (alwaysOn: boolean) => Promise<void>;
}) {
  const { settings, settingsLoaded, contents, retry } = useSandboxContents({
    client,
    sandbox,
    readEnabled,
  });
  const quiet = sandboxQuiet(sandbox);
  const [historyOpen, setHistoryOpen] = useState(false);
  const agentNames = new Map(
    contents?.workspaces.flatMap(({ agents }) =>
      agents.map((agent) => [agent.id, agentDisplayTitle(agent)] as const),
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
                  className="sandbox-runtime-details"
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
              <SandboxOverview
                sandbox={sandbox}
                contents={contents}
                stale={stale}
                permissions={permissions}
                createReason={createReason}
                onAction={onAction}
                onRetry={retry}
                onSelect={onSelect}
                onNavigate={onNavigate}
              />
            </>
          ),
        },
        {
          id: 'tools',
          label: 'Tools & Skills',
          lazy: true,
          content: (
            <SandboxAccess
              sandbox={sandbox}
              contents={contents}
              owner={readEnabled ? owner : undefined}
              active={selected === 'tools'}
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
