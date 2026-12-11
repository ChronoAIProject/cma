import { ResourceAccessDetails } from './ResourceAccessSummary';
import { SkeletonRows } from '../ui/Skeleton';
import { useEffect, useMemo, useState, type ComponentProps, type ReactNode } from 'react';
import { useOwnerViews } from './retainedOwnerViews';
import type { ResourceViewsClient } from './client';
import { routePath, type AppRoute } from '../routing/routes';
import { PageHeader } from '../ui/PageHeader';
import { StatusBadge } from '../ui/Badge';
import { useDocumentTitle } from '../ui/useDocumentTitle';
import { sandboxStatusPresentation } from '../sandbox/presentation';
import { accessibleSandboxObservation } from './HierarchyTree';
import { useAccessibleSandbox } from '../data/resourceAccess';
import { WorkspaceBranch } from './WorkspaceContents';
import { Button } from '../ui/Button';
import { resourceCount } from '../vocabulary/count';
import { observedAccess } from '../auth/accessPolicy';
import { useSignIn } from '../auth/context';
import styles from '../sandbox/SandboxPage.module.css';
import { useSandboxControl } from './useSandboxControl';
import { SandboxControls } from './SandboxControls';
import './SharedHierarchy.css';
import '../sandbox/SandboxPage.css';

export function SandboxAccessPage({
  client,
  id,
  personal,
  onNavigate,
  commandScope,
}: {
  readonly client?: ResourceViewsClient;
  readonly commandScope?: object;
  readonly id: string;
  readonly personal: ReactNode | ((accessUncertain: boolean) => ReactNode);
  readonly onNavigate: (route: AppRoute) => void;
}) {
  const views = useOwnerViews();
  const signIn = useSignIn();
  const retained =
    views !== undefined && views.client.resourceViews === client
      ? views.sandboxes.get(id)
      : undefined;
  const scope = useMemo(() => ({ client, id, views }), [client, id, views]);
  const [knownPersonal, setKnownPersonal] = useState<typeof scope>();
  const current = useAccessibleSandbox(
    client,
    id,
    (result) => {
      if (
        result.detail.access === 'shared' ||
        ['retiring', 'retired'].includes(result.detail.status)
      )
        views?.forgetSandbox(id);
      setKnownPersonal(result.detail.access === 'shared' ? undefined : scope);
    },
    views,
  );
  const gate = observedAccess(current.state, current.refreshing);
  useEffect(() => {
    if (gate.state !== 'error') return;
    window.addEventListener('online', current.reload);
    return () => window.removeEventListener('online', current.reload);
  }, [gate.state, current.reload]);
  useEffect(() => {
    if (current.state.status === 'error') views?.forgetSandbox(id);
  }, [current.state, views, id]);
  const shared =
    current.state.status === 'ready' && current.state.value.detail.access === 'shared'
      ? current.state.value
      : undefined;
  const localCommandScope = useMemo(() => ({ client }), [client]);
  const control = useSandboxControl(
    client,
    id,
    shared && gate.canAct
      ? {
          revision: shared.detail.revision,
          access: shared.access,
        }
      : undefined,
    current.reload,
    commandScope ?? localCommandScope,
  );
  const showPersonal =
    client === undefined ||
    (knownPersonal === scope && current.state.status !== 'error') ||
    (retained !== undefined && current.state.status === 'loading');
  useDocumentTitle(shared?.detail.name, showPersonal ? 'inherit' : 'task');
  if (knownPersonal !== undefined && current.state.status === 'error') setKnownPersonal(undefined);
  if (showPersonal)
    return typeof personal === 'function'
      ? personal(client !== undefined && !gate.canAct)
      : personal;
  if (current.state.status !== 'ready') {
    const pending = gate.state === 'checking' || current.refreshing;
    const needsSignIn = gate.state === 'sign_in_required' && signIn !== undefined;
    const missing = gate.reason === 'missing';
    const message = needsSignIn
      ? 'Sign in again to open this Sandbox.'
      : missing
        ? 'This Sandbox could not be found. Return to Agent Manager.'
        : gate.state === 'forbidden'
          ? 'Your account does not have permission to open this Sandbox.'
          : 'The current environment status could not be checked.';
    return (
      <section className="sandbox-page" aria-busy={pending || undefined}>
        <SandboxPageHeader
          heading={pending ? 'Opening Sandbox' : 'Sandbox unavailable'}
          onNavigate={onNavigate}
          actions={
            <Button
              aria-disabled={pending || undefined}
              onClick={() => {
                if (pending) return;
                if (needsSignIn) void signIn(routePath({ kind: 'sandbox', sandboxId: id }));
                else if (missing) onNavigate({ kind: 'agent_manager' });
                else current.reload();
              }}
            >
              {needsSignIn
                ? 'Sign in'
                : missing
                  ? 'Return to Agent Manager'
                  : gate.state === 'error'
                    ? 'Retry environment check'
                    : 'Check Sandbox access'}
            </Button>
          }
        />
        <SandboxPlaceholderBody pending={pending} label="Opening Sandbox" message={message} />
      </section>
    );
  }
  const sandbox = current.state.value.detail;
  return (
    <section className="sandbox-page">
      <SandboxPageHeader
        heading={sandbox.name}
        onNavigate={onNavigate}
        badge={
          <StatusBadge
            status={sandboxStatusPresentation(accessibleSandboxObservation(sandbox)).status}
          />
        }
        description={
          <>
            <ResourceAccessDetails client={client} access={current.state.value.access} />
            <p>
              {resourceCount(sandbox.workspace_count, 'Workspace')} ·{' '}
              {resourceCount(sandbox.agent_count, 'Agent')}
            </p>
          </>
        }
        actions={<Button onClick={current.reload}>Refresh Sandbox access</Button>}
      />
      <SandboxControls
        control={control}
        access={current.state.value.access}
        status={sandbox.status}
        revision={sandbox.revision}
      />
      <section className="sandbox-page__band">
        <h2>Workspaces</h2>
        {sandbox.workspaces.length === 0 ? (
          <p>No authorized Workspaces in this Sandbox.</p>
        ) : (
          <ul className="shared-hierarchy__workspaces">
            {sandbox.workspaces.map((workspace) => (
              <WorkspaceBranch
                key={workspace.id}
                client={client}
                id={workspace.id}
                sandboxId={id}
                name={workspace.name}
                onNavigate={onNavigate}
                onAccessChanged={current.reload}
              />
            ))}
          </ul>
        )}
      </section>
    </section>
  );
}

export function SandboxPageHeader({
  heading,
  onNavigate,
  ...header
}: Omit<ComponentProps<typeof PageHeader>, 'title' | 'breadcrumb'> & {
  readonly heading: string;
  readonly onNavigate: (route: AppRoute) => void;
}) {
  return (
    <PageHeader
      {...header}
      placement={styles.header}
      title={heading}
      breadcrumb={[
        {
          label: 'Agent Manager',
          href: routePath({ kind: 'agent_manager' }),
          onSelect: () => onNavigate({ kind: 'agent_manager' }),
        },
        { label: heading },
      ]}
    />
  );
}

export function SandboxPlaceholderBody({
  pending,
  label,
  message,
}: {
  readonly pending: boolean;
  readonly label: string;
  readonly message: string;
}) {
  return (
    <div className={styles.placeholder}>
      {pending ? <SkeletonRows rows={3} label={label} /> : <p role="alert">{message}</p>}
    </div>
  );
}
