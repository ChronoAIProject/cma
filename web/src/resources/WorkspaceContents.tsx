import pageStyles from '../sandbox/SandboxPage.module.css';
import { AsyncStatus } from '../ui/AsyncStatus';
import { useAccessSummaries } from './useAccessSummaries';
import { SkeletonRows } from '../ui/Skeleton';
import { ResourceAccessSummary, ResourceAccessDetails } from './ResourceAccessSummary';
import { useState, type ReactNode } from 'react';
import type { ResourceViewsClient } from './client';
import { routePath, type AppRoute } from '../routing/routes';
import { PageHeader } from '../ui/PageHeader';
import { Section } from '../ui/Section';
import { StatusBadge } from '../ui/Badge';
import { useDocumentTitle } from '../ui/useDocumentTitle';
import { useWorkspaceHierarchy } from '../data/resourceAccess';
import { ResourceLink } from './ResourceLink';
import { statusLabel } from '../vocabulary/status';
import { resourceCount } from '../vocabulary/count';
import {
  IconChevronDownOutline14,
  IconChevronRightOutline14,
  IconRefreshOutline16,
} from '../ui/icons';
import './SharedHierarchy.css';
import { Button } from '../ui/Button';
import { ResourceAccessRetry } from './ResourceAccessRetry';
import { useChannelFacts } from './useChannelFacts';
import { channelLabel } from './channelLabels';
import { environmentName } from '../sandbox/environmentDisplay';

export function WorkspaceBranch({
  client,
  id,
  sandboxId,
  name,
  onNavigate,
  onAccessChanged,
}: {
  readonly client: ResourceViewsClient;
  readonly id: string;
  readonly sandboxId: string;
  readonly name: string;
  readonly onNavigate: (route: AppRoute) => void;
  readonly onAccessChanged: () => void;
}) {
  const [open, setOpen] = useState(false);
  return (
    <li className={pageStyles['sandbox-page__workspace']}>
      <div className={pageStyles['sandbox-page__header']}>
        <h3>
          <ResourceLink route={{ kind: 'workspace', workspaceId: id }} onNavigate={onNavigate}>
            {name}
          </ResourceLink>
        </h3>
        <Button
          variant="outline"
          size="sm"
          icon={open ? <IconChevronDownOutline14 /> : <IconChevronRightOutline14 />}
          aria-label={`${open ? 'Hide' : 'Show'} Agents in ${name}`}
          aria-expanded={open}
          onClick={() => setOpen((value) => !value)}
        >
          {open ? 'Hide Agents' : 'Show Agents'}
        </Button>
      </div>
      {open ? (
        <WorkspaceContents
          client={client}
          id={id}
          sandboxId={sandboxId}
          onNavigate={onNavigate}
          onAccessChanged={onAccessChanged}
        />
      ) : null}
    </li>
  );
}

export function WorkspaceContents({
  client,
  id,
  sandboxId,
  personal,
  onNavigate,
  onAccessChanged,
}: {
  readonly client: ResourceViewsClient;
  readonly id: string;
  readonly sandboxId?: string;
  /**
   * The owner's own page, shown instead of this shared projection once the
   * accessible read classifies the Workspace as the viewer's own.
   */
  readonly personal?: ReactNode;
  readonly onNavigate: (route: AppRoute) => void;
  readonly onAccessChanged?: () => void;
}) {
  const current = useWorkspaceHierarchy(client, id, sandboxId, onAccessChanged);
  // Once classified as the viewer's own, stay on the owner page while access
  // is revalidated, so its state and reads are not torn down each time; only
  // a failed check returns to this classification.
  const [knownPersonal, setKnownPersonal] = useState<{ client: ResourceViewsClient; id: string }>();
  const owned =
    personal !== undefined &&
    sandboxId === undefined &&
    current.state.status === 'ready' &&
    current.state.value.detail.access !== 'shared';
  if (owned && (knownPersonal?.client !== client || knownPersonal.id !== id))
    setKnownPersonal({ client, id });
  if (knownPersonal !== undefined && current.state.status === 'error') setKnownPersonal(undefined);
  const showPersonal =
    owned ||
    (knownPersonal?.client === client &&
      knownPersonal.id === id &&
      current.state.status !== 'error');
  // The shared projection's per-Agent facts are not read for the owner page.
  const sharedAgents =
    current.state.status === 'ready' && !showPersonal
      ? current.state.value.detail.agents.map((agent) => agent.id)
      : [];
  const accessSummaries = useAccessSummaries(client, 'agent', sharedAgents, id);
  const channelFacts = useChannelFacts(
    client,
    sharedAgents,
    current.state.status === 'ready' && !showPersonal,
  );
  // The owner page names its own tab.
  useDocumentTitle(
    sandboxId === undefined && !showPersonal && current.state.status === 'ready'
      ? current.state.value.detail.name
      : undefined,
  );
  if (showPersonal) return personal;
  if (current.state.status === 'loading')
    return <SkeletonRows rows={2} label="Loading authorized Workspace" />;
  if (current.state.status === 'error')
    return (
      <section className={pageStyles['sandbox-page']} role="alert">
        <h1>Workspace unavailable</h1>
        <p>
          {sandboxId === undefined
            ? current.state.message
            : 'Check Workspace access and try again.'}
        </p>
        <ResourceAccessRetry
          pending={current.retrying}
          retryAt={current.state.retryAt}
          onRetry={current.reload}
        >
          Check Workspace access
        </ResourceAccessRetry>
      </section>
    );
  const workspace = current.state.value.detail;
  const agents = (
    <>
      {accessSummaries.pending ? (
        <AsyncStatus as="p" live="polite" className="sr-only">
          Checking Agent access…
        </AsyncStatus>
      ) : null}
      <ul
        className={pageStyles['sandbox-page__agents']}
        aria-busy={accessSummaries.pending || undefined}
      >
        {workspace.agents.map((agent) => (
          <li key={agent.id}>
            <div className={pageStyles['sandbox-page__header']}>
              <h3>
                <ResourceLink route={{ kind: 'agent', agentId: agent.id }} onNavigate={onNavigate}>
                  {sandboxId === undefined
                    ? agent.title?.trim() || 'Untitled agent'
                    : environmentName(agent.title, agent.id, 'Untitled agent')}
                </ResourceLink>
              </h3>
              <span>{statusLabel(agent.status)}</span>
            </div>
            <ResourceAccessSummary value={accessSummaries.get(agent.id)} />
            <p>{channelLabel(channelFacts.get(agent.id))}</p>
          </li>
        ))}
      </ul>
      {workspace.agents.length === 0 ? <p>No authorized Agents in this Workspace.</p> : null}
    </>
  );
  const worktrees = (
    <ul className="shared-hierarchy__worktrees" aria-label="Workspace Worktrees">
      {workspace.worktrees.map((worktree) => (
        <li key={worktree.id}>
          <span>
            {sandboxId === undefined
              ? worktree.name
              : environmentName(worktree.name, worktree.id, 'Worktree')}
          </span>
          <span>{statusLabel(worktree.status)}</span>
        </li>
      ))}
    </ul>
  );
  if (sandboxId !== undefined)
    return (
      <div>
        <ResourceAccessDetails client={client} access={current.state.value.access} />
        <p>
          {statusLabel(workspace.status)} · {resourceCount(workspace.agent_count, 'Agent')}
        </p>
        {agents}
        {worktrees}
      </div>
    );
  return (
    <section className={pageStyles['sandbox-page']}>
      <PageHeader
        breadcrumb={[
          {
            label: 'Agent Manager',
            href: routePath({ kind: 'agent_manager' }),
            onSelect: () => onNavigate({ kind: 'agent_manager' }),
          },
          { label: workspace.name },
        ]}
        title={workspace.name}
        badge={<StatusBadge status={workspace.status} live />}
        description={<ResourceAccessDetails client={client} access={current.state.value.access} />}
        actions={
          <Button
            variant="outline"
            size="sm"
            icon={<IconRefreshOutline16 />}
            aria-label="Refresh Workspace access"
            onClick={current.reload}
          >
            Refresh
          </Button>
        }
      />
      <Section title="Agents">{agents}</Section>
      <Section title="Worktrees">{worktrees}</Section>
    </section>
  );
}
