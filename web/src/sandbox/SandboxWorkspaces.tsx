import pageStyles from './SandboxPage.module.css';
import sectionStyles from '../ui/Section.module.css';
import type { SandboxDetail } from '../api/types';
import type { Ref } from 'react';
import type { AppRoute } from '../routing/routes';
import type { TreeAction, TreePermissions } from '../shell/Tree';
import { useCommand } from '../data/command/useCommand';
import { createWorkspace } from '../data/workspaces/create';
import { ResourceLink } from '../resources/ResourceLink';
import type { SandboxContents } from '../resources/retainedOwnerViews';
import { SandboxChildBadge } from './SandboxChildBadge';
import { AsyncStatus } from '../ui/AsyncStatus';
import { Button } from '../ui/Button';
import { Card } from '../ui/Card';
import { CommandFeedback } from '../ui/CommandFeedback';
import { ListRow } from '../ui/ListRow';
import { IconFolderOpenOutline16, IconPlusOutline16 } from '../ui/icons';
import { Skeleton } from '../ui/Skeleton';
import { sandboxChildrenReadable } from './lifecycle';
import {
  environmentMetadata,
  environmentName,
  environmentPublicUrl,
  environmentRepositoryVersionStatus,
  environmentWorkspacePath,
  missingWorkspaceDetails,
} from './environmentDisplay';

export function SandboxWorkspaces({
  sandbox,
  contents,
  permissions,
  createReason,
  onRetry,
  onWorkspaceCreated,
  onAction,
  onNavigate,
  headingRef,
}: {
  readonly sandbox: SandboxDetail;
  readonly contents?: SandboxContents;
  readonly permissions: TreePermissions;
  /** Why no Workspace or Agent can start in this Sandbox now, if one cannot. */
  readonly createReason?: string;
  readonly onRetry: () => void;
  readonly onWorkspaceCreated: () => void;
  readonly onAction: (action: TreeAction) => void;
  readonly onNavigate: (route: AppRoute) => void;
  readonly headingRef?: Ref<HTMLHeadingElement>;
}) {
  // The dialog can close before the answer is known. The question stays with the list.
  const create = useCommand(createWorkspace, sandbox.id, onWorkspaceCreated);
  const workspaces = contents?.workspaces ?? [];
  const unresolved = missingWorkspaceDetails(sandbox, workspaces);
  const pending = !contents?.failed && (contents === undefined || unresolved.length > 0);
  const loadingList = pending && workspaces.length === 0;
  return (
    <section aria-label="Workspaces">
      <div className={pageStyles['sandbox-page__toolbar']}>
        <h2
          className={`${sectionStyles.sectionTitle} ${pageStyles.workspaceHeading}`}
          id="workspaces"
          ref={headingRef}
          tabIndex={-1}
        >
          Workspaces
        </h2>
        {permissions.createWorkspace ? (
          <Button
            size="responsive"
            variant="outline"
            icon={<IconPlusOutline16 />}
            disabled={createReason !== undefined}
            title={createReason}
            onClick={() => onAction({ kind: 'new_workspace', sandboxId: sandbox.id })}
          >
            Add workspace
          </Button>
        ) : null}
      </div>
      <CommandFeedback command={create} />
      {!sandboxChildrenReadable(sandbox) ? (
        <p>
          {['retiring', 'retired'].includes(sandbox.status)
            ? 'Workspaces are no longer available in this Sandbox.'
            : 'Workspaces appear here when the Sandbox is ready.'}
        </p>
      ) : (
        <div
          role={loadingList ? 'status' : 'region'}
          aria-label={loadingList ? 'Loading workspaces' : 'Workspace list'}
        >
          <Card layout="list" placement={pageStyles.workspaceRows}>
            {!pending && workspaces.length === 0 && unresolved.length === 0 && (
              <ListRow
                title="No workspaces yet"
                description="Workspaces in this environment will appear here."
              />
            )}
            {workspaces.map((workspace) => {
              const name = environmentName(workspace.name, workspace.id, 'Workspace');
              const path = environmentWorkspacePath(workspace.path);
              const reason =
                createReason ??
                (workspace.status === 'ready' ? undefined : 'The Workspace is not ready.');
              const source = workspace.source;
              return (
                <div key={workspace.id} className={pageStyles.workspaceEntry}>
                  <ListRow
                    leading={<IconFolderOpenOutline16 />}
                    title={
                      <ResourceLink
                        route={{ kind: 'workspace', workspaceId: workspace.id }}
                        onNavigate={onNavigate}
                      >
                        {path ? <code className={pageStyles.workspacePath}>{path}</code> : name}
                      </ResourceLink>
                    }
                    description={
                      <span className={pageStyles.workspaceMetadata}>
                        {workspace.agentCount} {workspace.agentCount === 1 ? 'task' : 'tasks'}
                        <SandboxChildBadge sandbox={sandbox} status={workspace.status} />
                      </span>
                    }
                    trailing={
                      permissions.createAgent && (
                        <Button
                          variant="outline"
                          size="responsive"
                          icon={<IconPlusOutline16 />}
                          disabled={reason !== undefined}
                          title={reason}
                          aria-label={`New agent in ${name}`}
                          onClick={() =>
                            onAction({
                              kind: 'new_agent',
                              workspaceId: workspace.id,
                              workspaceLabel: workspace.name,
                            })
                          }
                        >
                          New agent here
                        </Button>
                      )
                    }
                  />
                  {source.type === 'empty' ? null : (
                    <details className={pageStyles['sandbox-runtime-details']}>
                      <summary>Repository details</summary>
                      <p>{environmentPublicUrl(source.url) ?? 'Repository unavailable'}</p>
                      <dl>
                        <div>
                          <dt>Branch or tag</dt>
                          <dd>{environmentMetadata(source.reference, 'Default branch')}</dd>
                        </div>
                        {source.type === 'repository_snapshot' ? (
                          <div>
                            <dt>Source version</dt>
                            <dd>{environmentRepositoryVersionStatus(source.source_commit)}</dd>
                          </div>
                        ) : null}
                        {source.type === 'repository_snapshot' || workspace.resolvedCommit ? (
                          <div>
                            <dt>Checked-out version</dt>
                            <dd>{environmentRepositoryVersionStatus(workspace.resolvedCommit)}</dd>
                          </div>
                        ) : null}
                      </dl>
                    </details>
                  )}
                  {workspace.failure ? (
                    <p>Workspace needs attention. Open the Workspace to check its status.</p>
                  ) : null}
                </div>
              );
            })}
            {(pending && unresolved.length === 0 ? [sandbox] : unresolved).map(
              ({ id, name }, index) => {
                if (pending)
                  return (
                    <ListRow
                      key={id}
                      leading={<Skeleton width={16} height={16} />}
                      title={<Skeleton width={108} />}
                      description={<Skeleton width={146} height={10} />}
                    />
                  );
                const completeFailure = index === 0 && workspaces.length === 0;
                const description = completeFailure
                  ? 'A current workspace list is unavailable.'
                  : 'Details unavailable.';
                return (
                  <ListRow
                    key={id}
                    leading={!completeFailure && <IconFolderOpenOutline16 />}
                    title={
                      completeFailure
                        ? 'Workspaces not reported'
                        : environmentName(name, id, 'Workspace')
                    }
                    description={
                      index === 0 ? (
                        <AsyncStatus as="span" live="polite">
                          {description}
                        </AsyncStatus>
                      ) : (
                        description
                      )
                    }
                    trailing={
                      index === 0 && (
                        <Button
                          size="responsive"
                          variant="outline"
                          aria-label="Retry loading workspaces"
                          onClick={onRetry}
                        >
                          Retry
                        </Button>
                      )
                    }
                  />
                );
              },
            )}
          </Card>
        </div>
      )}
    </section>
  );
}
