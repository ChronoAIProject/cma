import pageStyles from '../sandbox/SandboxPage.module.css';
import { ResourceAccessDetails } from './ResourceAccessSummary';
import { SkeletonRows } from '../ui/Skeleton';
import {
  useCallback,
  useEffect,
  useLayoutEffect,
  useMemo,
  useRef,
  useState,
  type ReactNode,
} from 'react';
import { useOwnerViews } from './retainedOwnerViews';
import type { ResourceViewsClient } from './client';
import { routePath, type AppRoute } from '../routing/routes';
import { PageHeader } from '../ui/PageHeader';
import { PageShell } from '../ui/PageShell';
import { Section } from '../ui/Section';
import { ResourceLink } from './ResourceLink';
import { StatusBadge } from '../ui/Badge';
import { useDocumentTitle } from '../ui/useDocumentTitle';
import { sandboxStatusPresentation } from '../sandbox/presentation';
import { environmentName } from '../sandbox/environmentDisplay';
import { accessibleSandboxObservation } from './HierarchyTree';
import { useAccessibleSandbox } from '../data/resourceAccess';
import { WorkspaceBranch } from './WorkspaceContents';
import { Button } from '../ui/Button';
import { IconRefreshOutline16 } from '../ui/icons';
import { resourceCount } from '../vocabulary/count';
import { observedAccess } from '../auth/accessPolicy';
import { useSignIn } from '../auth/context';
import { useSandboxControl } from './useSandboxControl';
import { useResourceAuthority } from '../data/resourceQuery';
import { RuntimeDisclosure, SandboxRuntimeAccess } from '../sandbox/SandboxRuntimeDisclosure';
import { SandboxActionsAnchor } from '../sandbox/SandboxActionsAnchor';
import { recoverFocus } from '../ui/plate';
import { SandboxControls } from './SandboxControls';
import { ResourceAccessRetry } from './ResourceAccessRetry';
import './SharedHierarchy.css';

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
  const actionsScope = useMemo(() => ({ scope, subject, epoch }), [scope, subject, epoch]);
  const actionsButton = useRef<{ scope: typeof actionsScope; button: HTMLButtonElement | null }>(
    null,
  );
  const pendingActionsFocus = useRef<typeof actionsScope | null>(null);
  const actionsFocus = useMemo(
    () => ({
      attach(button: HTMLButtonElement | null) {
        actionsButton.current = { scope: actionsScope, button };
        if (!button || pendingActionsFocus.current !== actionsScope) return;
        pendingActionsFocus.current = null;
        queueMicrotask(() => {
          if (actionsButton.current?.button !== button) return;
          const { activeElement, body } = button.ownerDocument;
          const heading = button.closest('header')?.querySelector('h1');
          if (activeElement === body || activeElement === heading)
            recoverFocus(button, { preventScroll: true });
        });
      },
      getReturnFocus() {
        if (actionsButton.current?.scope !== actionsScope) return null;
        const { button } = actionsButton.current;
        // Session renewal can enable dismissal before the owner view remounts.
        if (!button) pendingActionsFocus.current = actionsScope;
        return button;
      },
    }),
    [actionsScope],
  );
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
    if (shared || ownerWithdrawn) pendingActionsFocus.current = null;
  }, [shared, ownerWithdrawn]);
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
      size="responsive"
      pending={gate.state === 'checking' || current.retrying}
      retryAt={gate.retryAt}
      onRetry={current.reload}
    >
      {gate.state === 'error' ? 'Retry environment check' : 'Check Sandbox access'}
    </ResourceAccessRetry>
  );
  const sharedName = shared && environmentName(shared.detail.name, id, 'Sandbox');
  useDocumentTitle(sharedName, showPersonal ? 'inherit' : 'task');
  if (showPersonal)
    return (
      <SandboxActionsAnchor value={actionsFocus}>
        <SandboxRuntimeAccess value={{ disclosure, revision }}>
          {typeof personal === 'function'
            ? personal(
                client !== undefined && current.personal !== 'fresh',
                gate.state === 'error' ? retry : undefined,
              )
            : personal}
        </SandboxRuntimeAccess>
      </SandboxActionsAnchor>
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
          : 'We couldn’t check this Sandbox.';
    return (
      <section
        className={pageStyles.environment}
        aria-busy={pending || undefined}
        onFocusCapture={disclosure.discard}
      >
        <PageShell
          title={
            pending ? 'Opening Sandbox' : needsSignIn ? 'Sign in required' : 'Sandbox unavailable'
          }
          description={<span className={pageStyles.identity} aria-hidden="true" />}
          actions={
            needsSignIn ? (
              <Button
                variant="primary"
                size="responsive"
                onClick={() => void signIn(routePath({ kind: 'sandbox', sandboxId: id }))}
              >
                Sign in
              </Button>
            ) : (
              retry
            )
          }
        >
          <SandboxPlaceholderBody pending={pending} label="Opening Sandbox" message={message} />
          <ResourceLink route={{ kind: 'agent_manager' }} onNavigate={onNavigate}>
            Return to Agent Manager
          </ResourceLink>
        </PageShell>
      </section>
    );
  }
  const sandbox = current.state.value.detail;
  const name = environmentName(sandbox.name, id, 'Sandbox');
  return (
    <section className={pageStyles['sandbox-page']}>
      <PageHeader
        placement={pageStyles.header}
        title={name}
        breadcrumb={[
          {
            label: 'Agent Manager',
            href: routePath({ kind: 'agent_manager' }),
            onSelect: () => onNavigate({ kind: 'agent_manager' }),
          },
          { label: name },
        ]}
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
      <Section title="Workspaces">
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
                name={environmentName(workspace.name, workspace.id, 'Workspace')}
                onNavigate={onNavigate}
                onAccessChanged={refresh}
              />
            ))}
          </ul>
        )}
      </Section>
    </section>
  );
}

// Keep the same PageShell element when the owner view moves from opening to ready.
export function renderSandboxPagePlaceholder(pending: boolean, actions: ReactNode) {
  return (
    <section className={pageStyles.environment} aria-busy={pending || undefined}>
      <PageShell
        title={pending ? 'Sandbox' : 'Sandbox unavailable'}
        description={<span className={pageStyles.identity} aria-hidden="true" />}
        actions={actions}
      >
        <SandboxPlaceholderBody
          pending={pending}
          label="Loading Sandbox"
          message="We couldn’t check this Sandbox."
        />
      </PageShell>
    </section>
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
    <div className={pageStyles.placeholder}>
      {pending ? <SkeletonRows rows={3} label={label} /> : <p role="alert">{message}</p>}
    </div>
  );
}
