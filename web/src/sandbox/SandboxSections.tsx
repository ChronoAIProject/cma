import type { ReactNode, Ref } from 'react';
import { agentDisplayTitle } from '../agent/presentation';
import type { CmaWebClient } from '../api/client';
import type { SandboxDetail } from '../api/types';
import type { AppRoute } from '../routing/routes';
import type { TreeAction, TreePermissions } from '../shell/Tree';
import { LifecycleProgress } from './LifecycleProgress';
import { SandboxAccess } from './SandboxAccess';
import { SandboxActivity } from './SandboxActivity';
import { SandboxOverview } from './SandboxOverview';
import { SandboxInterruptionHistory } from './SandboxRecoveryNotice';
import { SandboxTabs } from './SandboxTabs';
import { SandboxWorkspaces } from './SandboxWorkspaces';
import { sandboxCheckpointCaptureHeld } from './lifecycle';
import { sandboxHasParkedRuntimeUpdate } from './parkedRuntimeUpdate';
import { sandboxProgressCopy } from '../vocabulary/sandboxProgress';
import type { SandboxTab } from './sandboxTabRoute';
import { useSandboxContents } from './useSandboxContents';

/** An active Sandbox with nothing recorded in flight has no progress to follow. */
export function sandboxQuiet(sandbox: SandboxDetail): boolean {
  const lifecycle = sandbox.lifecycle;
  return (
    sandbox.status === 'active' &&
    lifecycle?.operation === undefined &&
    !sandboxCheckpointCaptureHeld(sandbox) &&
    !sandboxHasParkedRuntimeUpdate(sandbox)
  );
}

/**
 * The tabbed body of the owner Sandbox page — the shared style contracts
 *
 * It owns the reads of the Sandbox's settings and children, which every tab
 * shares, so its owner keys it by Sandbox, owner and pinned profile.
 */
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
  activityTab,
  onSelect,
  onAction,
  onNavigate,
  onAlwaysOnChange,
}: {
  readonly client: CmaWebClient;
  readonly sandbox: SandboxDetail;
  /** The signed-in viewer, when they own this Sandbox. */
  readonly owner?: string;
  readonly observedAt: string;
  readonly permissions: TreePermissions;
  readonly busy: boolean;
  readonly stale: boolean;
  readonly readEnabled: boolean;
  readonly createReason?: string;
  readonly runtime?: ReactNode;
  readonly selected: SandboxTab;
  readonly activityTab?: Ref<HTMLButtonElement>;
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
  const agentNames = new Map(
    contents?.workspaces.flatMap(({ agents }) =>
      agents.map((agent) => [agent.id, agentDisplayTitle(agent)] as const),
    ),
  );
  return (
    <SandboxTabs
      label="Sandbox sections"
      selected={selected}
      onSelect={onSelect}
      tabs={[
        {
          id: 'overview',
          label: 'Overview',
          content: (
            <SandboxOverview
              sandbox={sandbox}
              contents={contents}
              settings={settings}
              settingsLoaded={settingsLoaded}
              onRetry={retry}
              runtime={runtime}
              busy={busy}
              stale={stale}
              onAlwaysOnChange={onAlwaysOnChange}
            />
          ),
        },
        {
          id: 'workspaces',
          label: 'Workspaces',
          content: (
            <SandboxWorkspaces
              sandbox={sandbox}
              contents={contents}
              permissions={permissions}
              createReason={createReason}
              onRetry={retry}
              onAction={onAction}
              onNavigate={onNavigate}
            />
          ),
        },
        {
          id: 'access',
          label: 'Access',
          content: (
            <SandboxAccess
              sandbox={sandbox}
              contents={contents}
              settings={settings}
              owner={owner}
              active={selected === 'access'}
              onRetry={retry}
            />
          ),
        },
        {
          id: 'activity',
          label: 'Activity',
          buttonRef: activityTab,
          lazy: true,
          content: (
            <section className="sandbox-page__band" aria-label="Activity">
              <h2>Activity</h2>
              {sandboxQuiet(sandbox) ? (
                <>
                  <p>No Sandbox operation is in progress.</p>
                  <p>{sandboxProgressCopy.savedHome}</p>
                  <SandboxActivity
                    client={client}
                    sandboxId={sandbox.id}
                    agentNames={agentNames}
                    settled
                  />
                </>
              ) : (
                <LifecycleProgress
                  client={client}
                  sandbox={sandbox}
                  agentNames={agentNames}
                  observedAt={observedAt}
                  stale={stale}
                />
              )}
              <SandboxInterruptionHistory sandbox={sandbox} />
            </section>
          ),
        },
      ]}
    />
  );
}
