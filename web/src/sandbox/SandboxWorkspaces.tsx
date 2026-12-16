import type { SandboxDetail } from '../api/types';
import type { Ref } from 'react';
import type { AppRoute } from '../routing/routes';
import type { TreeAction, TreePermissions } from '../shell/Tree';
import { ResourceLink } from '../resources/ResourceLink';
import type { SandboxContents } from '../resources/retainedOwnerViews';
import { Alert } from '../ui/Alert';
import styles from './SandboxBand.module.css';
import { SandboxChildBadge } from './SandboxChildBadge';
import { Button } from '../ui/Button';
import { IconPlusOutline16 } from '../ui/icons';
import { SkeletonRows } from '../ui/Skeleton';
import { sandboxChildrenReadable } from './lifecycle';

export function SandboxWorkspaces({
  sandbox,
  contents,
  permissions,
  createReason,
  onRetry,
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
  readonly onAction: (action: TreeAction) => void;
  readonly onNavigate: (route: AppRoute) => void;
  readonly headingRef?: Ref<HTMLHeadingElement>;
}) {
  return (
    <section className="sandbox-page__band" aria-label="Workspaces">
      <div className="sandbox-page__toolbar">
        <h2 id="workspaces" ref={headingRef} tabIndex={-1}>
          Workspaces
        </h2>
        {permissions.createWorkspace ? (
          <Button
            variant="outline"
            size="sm"
            icon={<IconPlusOutline16 />}
            disabled={createReason !== undefined}
            title={createReason}
            onClick={() => onAction({ kind: 'new_workspace', sandboxId: sandbox.id })}
          >
            New workspace
          </Button>
        ) : null}
      </div>
      {!sandboxChildrenReadable(sandbox) ? (
        <p>
          {['retiring', 'retired'].includes(sandbox.status)
            ? 'Workspaces are no longer available in this Sandbox.'
            : 'Workspaces appear here when the Sandbox is ready.'}
        </p>
      ) : contents === undefined ? (
        <SkeletonRows rows={2} label="Loading workspaces" />
      ) : (
        <>
          {contents.failed ? (
            <Alert
              placement={styles.alertPlacement}
              tone="warning"
              actions={
                <Button variant="outline" size="sm" onClick={onRetry}>
                  Try again
                </Button>
              }
            >
              Some workspace or agent details are unavailable.
            </Alert>
          ) : null}
          {contents.workspaces.length === 0 ? (
            contents.failed ? null : (
              <p>No workspaces</p>
            )
          ) : (
            <div className="sandbox-table" role="region" aria-label="Workspace list" tabIndex={0}>
              <table>
                <thead>
                  <tr>
                    <th scope="col">Workspace</th>
                    <th scope="col">Path</th>
                    <th scope="col">Source</th>
                    <th scope="col" className="sandbox-table__actions">
                      Actions
                    </th>
                  </tr>
                </thead>
                <tbody>
                  {contents.workspaces.map((workspace) => {
                    const reason =
                      createReason ??
                      (workspace.status === 'ready' ? undefined : 'The Workspace is not ready.');
                    return (
                      <tr key={workspace.id}>
                        <th scope="row">
                          <span className="sandbox-table__agent">
                            <ResourceLink
                              route={{ kind: 'workspace', workspaceId: workspace.id }}
                              onNavigate={onNavigate}
                            >
                              {workspace.name}
                            </ResourceLink>
                            <SandboxChildBadge sandbox={sandbox} status={workspace.status} />
                          </span>
                        </th>
                        <td>
                          <code>{workspace.path}</code>
                        </td>
                        <td>
                          {workspace.source.type === 'empty' ? null : (
                            <div className="sandbox-page__hint">
                              <span>{workspace.source.url}</span>
                              {workspace.source.type === 'repository_snapshot' ? (
                                <dl>
                                  <div>
                                    <dt>Requested ref</dt>
                                    <dd>{workspace.source.reference ?? 'Default branch'}</dd>
                                  </div>
                                  <div>
                                    <dt>Source commit</dt>
                                    <dd>
                                      <code>
                                        {workspace.source.source_commit ?? 'Not prepared yet'}
                                      </code>
                                    </dd>
                                  </div>
                                  <div>
                                    <dt>Checkout commit</dt>
                                    <dd>
                                      <code>{workspace.resolvedCommit ?? 'Not prepared yet'}</code>
                                    </dd>
                                  </div>
                                </dl>
                              ) : (
                                <>
                                  {workspace.source.reference ? (
                                    <> · {workspace.source.reference}</>
                                  ) : null}
                                  {workspace.resolvedCommit ? (
                                    <>
                                      {' '}
                                      · <code>{workspace.resolvedCommit}</code>
                                    </>
                                  ) : null}
                                </>
                              )}
                            </div>
                          )}
                          {workspace.failure ? (
                            <p>{workspace.failure.remediation ?? workspace.failure.detail}</p>
                          ) : null}
                        </td>
                        <td className="sandbox-table__actions">
                          {permissions.createAgent ? (
                            <Button
                              variant="outline"
                              size="sm"
                              icon={<IconPlusOutline16 />}
                              disabled={reason !== undefined}
                              title={reason}
                              aria-label={`New agent in ${workspace.name}`}
                              onClick={() =>
                                onAction({
                                  kind: 'new_agent',
                                  workspaceId: workspace.id,
                                  workspaceLabel: workspace.name || workspace.path,
                                })
                              }
                            >
                              New agent here
                            </Button>
                          ) : null}
                        </td>
                      </tr>
                    );
                  })}
                </tbody>
              </table>
            </div>
          )}
        </>
      )}
    </section>
  );
}
