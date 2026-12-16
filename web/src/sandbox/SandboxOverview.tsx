import { useState } from 'react';
import type { SandboxDetail } from '../api/types';
import { agentDisplayTitle } from '../agent/presentation';
import type { AppRoute } from '../routing/routes';
import { ResourceLink } from '../resources/ResourceLink';
import type { SandboxContents } from '../resources/retainedOwnerViews';
import { ReferenceLink } from '../profiles/ReferenceLink';
import { Alert } from '../ui/Alert';
import styles from './SandboxBand.module.css';
import { Button } from '../ui/Button';
import {
  IconChevronDownOutline14,
  IconChevronRightOutline14,
  IconPlusOutline16,
} from '../ui/icons';
import type { TreeAction, TreePermissions } from '../shell/Tree';
import { SkeletonRows } from '../ui/Skeleton';
import { sandboxChildrenReadable } from './lifecycle';
import { SandboxChildBadge } from './SandboxChildBadge';
import { optionalSandboxServices } from './SandboxAccess';
import type { SandboxTab } from './sandboxTabRoute';

const taskPreviewLimit = 5;

export function SandboxOverview({
  sandbox,
  contents,
  stale,
  permissions,
  createReason,
  onAction,
  onRetry,
  onSelect,
  onNavigate,
}: {
  readonly sandbox: SandboxDetail;
  readonly contents?: SandboxContents;
  readonly stale: boolean;
  readonly permissions: TreePermissions;
  readonly createReason?: string;
  readonly onAction: (action: TreeAction) => void;
  readonly onRetry: () => void;
  readonly onSelect: (tab: SandboxTab) => void;
  readonly onNavigate: (route: AppRoute) => void;
}) {
  const [showAll, setShowAll] = useState(false);
  const tasks = contents?.workspaces.flatMap((workspace) =>
    workspace.agents
      .filter((agent) => agent.status !== 'deleted')
      .map((agent) => ({ agent, workspace })),
  );
  const tools = optionalSandboxServices(sandbox, contents);
  const directories = sandbox.workspaces.filter(({ status }) => status !== 'removed').length;
  const workspacePath = directories === 1 ? contents?.workspaces[0]?.path : undefined;
  return (
    <>
      <section className="sandbox-page__band" aria-label="Tasks">
        <div className="sandbox-page__toolbar">
          <h2>Tasks</h2>
          {permissions.createAgent ? (
            <Button
              variant="outline"
              size="sm"
              icon={<IconPlusOutline16 />}
              disabled={createReason !== undefined}
              title={createReason}
              onClick={() => onAction({ kind: 'new_agent', sandboxId: sandbox.id })}
            >
              New task
            </Button>
          ) : null}
        </div>
        {stale ? <p>This is the last confirmed status. Refresh to check again.</p> : null}
        {!sandboxChildrenReadable(sandbox) ? (
          <p>Tasks appear when the environment is ready.</p>
        ) : tasks === undefined ? (
          <SkeletonRows rows={2} label="Loading tasks" />
        ) : (
          <>
            {contents?.failed ? (
              <Alert
                placement={styles.alertPlacement}
                tone="warning"
                live={false}
                actions={
                  <Button variant="outline" size="sm" onClick={onRetry}>
                    Try again
                  </Button>
                }
              >
                Some tasks could not be loaded.
              </Alert>
            ) : tasks.length === 0 ? (
              <p>No tasks yet</p>
            ) : null}
            <ul className="sandbox-table__agents sandbox-overview__tasks">
              {(showAll ? tasks : tasks.slice(0, taskPreviewLimit)).map(({ agent, workspace }) => (
                <li key={agent.id}>
                  <div className="sandbox-table__agent">
                    <ResourceLink
                      route={{ kind: 'agent', agentId: agent.id }}
                      onNavigate={onNavigate}
                    >
                      {agentDisplayTitle(agent)}
                    </ResourceLink>
                    <SandboxChildBadge sandbox={sandbox} status={agent.status} agent={agent} />
                  </div>
                  {directories > 1 ? (
                    <span className="sandbox-page__hint">{workspace.name}</span>
                  ) : null}
                </li>
              ))}
            </ul>
            {tasks.length > taskPreviewLimit ? (
              <div className="sandbox-page__disclosure-row">
                <Button
                  variant="outline"
                  size="sm"
                  icon={showAll ? <IconChevronDownOutline14 /> : <IconChevronRightOutline14 />}
                  aria-expanded={showAll}
                  onClick={() => setShowAll((current) => !current)}
                >
                  {showAll ? 'Show fewer tasks' : 'View all tasks'}
                </Button>
              </div>
            ) : null}
          </>
        )}
      </section>
      <section className="sandbox-page__band" aria-label="Tools and skills summary">
        <div className="sandbox-page__toolbar">
          <h2>Tools &amp; Skills</h2>
          <Button variant="outline" size="sm" onClick={() => onSelect('tools')}>
            Manage tools and skills
          </Button>
        </div>
        <div className="sandbox-overview__summary">
          <div>
            <h3>Authorized tools</h3>
            {tools === undefined ? (
              <p>Access not yet confirmed</p>
            ) : tools.length ? (
              <ul className="sandbox-page__references">
                {tools.map((id) => (
                  <li key={id}>
                    <ReferenceLink kind="service" id={id} />
                  </li>
                ))}
              </ul>
            ) : (
              <p>No optional tools</p>
            )}
          </div>
          <div>
            <h3>Skills</h3>
          </div>
        </div>
      </section>
      <section className="sandbox-page__band" aria-label="Machine summary">
        <div className="sandbox-page__toolbar">
          <h2>Machine</h2>
          <Button variant="outline" size="sm" onClick={() => onSelect('machine')}>
            Machine details
          </Button>
        </div>
        <p>
          {workspacePath ? (
            <code>{workspacePath}</code>
          ) : (
            <>
              {directories} {directories === 1 ? 'Workspace' : 'Workspaces'}
            </>
          )}
        </p>
      </section>
    </>
  );
}
