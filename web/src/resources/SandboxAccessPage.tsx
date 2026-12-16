import { ResourceAccessDetails } from './ResourceAccessSummary';
import { SkeletonRows } from '../ui/Skeleton';
import {
  useCallback,
  useEffect,
  useLayoutEffect,
  useMemo,
  useState,
  type ComponentProps,
  type ReactNode,
} from 'react';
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
import { IconRefreshOutline16 } from '../ui/icons';
import { resourceCount } from '../vocabulary/count';
import { observedAccess } from '../auth/accessPolicy';
import { useSignIn } from '../auth/context';
import styles from '../sandbox/SandboxPage.module.css';
import { useSandboxControl } from './useSandboxControl';
import { useResourceAuthority } from '../data/resourceQuery';
import { RuntimeDisclosure, SandboxRuntimeAccess } from '../sandbox/SandboxRuntimeDisclosure';
import { SandboxControls } from './SandboxControls';
import { ResourceAccessRetry } from './ResourceAccessRetry';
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
  readonly personal: ReactNode | ((accessUncertain: boolean, retry?: ReactNode) => ReactNode);
  readonly onNavigate: (route: AppRoute) => void;
}) {
  const views = useOwnerViews();
  const signIn = useSignIn();
  const scope = useMemo(() => ({ client, id, views }), [client, id, views]);
  const { subject, epoch, session, enabled } = useResourceAuthority();
  const [machine, setMachine] = useState(() => ({
    scope,
    subject,
    epoch,
    disclosure: new RuntimeDisclosure(),
  }));
  if (machine.scope !== scope || machine.subject !== subject || machine.epoch !== epoch)
    setMachine({ scope, subject, epoch, disclosure: new RuntimeDisclosure() });
  const { disclosure } = machine;
  const current = useAccessibleSandbox(client, id, views);
  const gate = observedAccess(current.state, current.refreshing);
  const { refresh: scheduleRefresh } = current;
  const refresh = useCallback(() => scheduleRefresh('event'), [scheduleRefresh]);
  useEffect(() => {
    if (gate.state !== 'error') return;
    window.addEventListener('online', refresh);
    return () => window.removeEventListener('online', refresh);
  }, [gate.state, refresh]);
  useLayoutEffect(() => {
    if (current.forgetPersonal) views?.forgetSandbox(id);
  }, [current.forgetPersonal, views, id]);
  const shared =
    current.state.status === 'ready' && current.state.value.detail.access === 'shared'
      ? current.state.value
      : undefined;
  const ownerWithdrawn = enabled && current.forgetPersonal;
  useLayoutEffect(() => {
    if (shared || ownerWithdrawn) disclosure.discard();
    else if (current.personal === 'fresh' && session && current.leaseUntil !== undefined)
      disclosure.verify(session, current.leaseUntil);
  }, [current.personal, current.leaseUntil, ownerWithdrawn, disclosure, session, shared]);
  const control = useSandboxControl(
    client,
    id,
    shared && gate.canAct
      ? {
          revision: shared.detail.revision,
          access: shared.access,
        }
      : undefined,
    refresh,
    commandScope ?? scope,
  );
  const showPersonal = client === undefined || current.personal !== 'withdrawn';
  const revision =
    current.personal === 'fresh' && current.state.status === 'ready'
      ? current.state.value.detail.revision
      : undefined;
  const retry = (
    <ResourceAccessRetry
      pending={gate.state === 'checking' || current.retrying}
      retryAt={gate.retryAt}
      onRetry={current.reload}
    >
      {gate.state === 'error' ? 'Retry environment check' : 'Check Sandbox access'}
    </ResourceAccessRetry>
  );
  useDocumentTitle(shared?.detail.name, showPersonal ? 'inherit' : 'task');
  if (showPersonal)
    return (
      <SandboxRuntimeAccess value={{ disclosure, revision }}>
        {typeof personal === 'function'
          ? personal(
              client !== undefined && current.personal !== 'fresh',
              gate.state === 'error' ? retry : undefined,
            )
          : personal}
      </SandboxRuntimeAccess>
    );
  if (current.state.status !== 'ready' || !shared) {
    const pending = gate.state === 'checking' || current.retrying;
    const needsSignIn = gate.state === 'sign_in_required' && signIn !== undefined;
    const message = needsSignIn
      ? 'Sign in to open this Sandbox.'
      : gate.reason === 'missing'
        ? 'This Sandbox can’t be opened. Check again or return to Agent Manager.'
        : gate.state === 'forbidden'
          ? 'Your account does not have permission to open this Sandbox.'
          : 'The current environment status could not be checked.';
    return (
      <section
        className="sandbox-page"
        aria-busy={pending || undefined}
        onFocusCapture={disclosure.discard}
      >
        <SandboxPageHeader
          heading={
            pending ? 'Opening Sandbox' : needsSignIn ? 'Sign in required' : 'Sandbox unavailable'
          }
          onNavigate={onNavigate}
          actions={
            needsSignIn ? (
              <Button
                variant="primary"
                onClick={() => void signIn(routePath({ kind: 'sandbox', sandboxId: id }))}
              >
                Sign in
              </Button>
            ) : (
              retry
            )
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
        actions={
          <Button
            variant="outline"
            size="sm"
            icon={<IconRefreshOutline16 />}
            aria-label="Refresh Sandbox access"
            onClick={current.reload}
          >
            Refresh
          </Button>
        }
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
                onAccessChanged={refresh}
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
