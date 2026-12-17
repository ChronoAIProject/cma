import { ProfileMenu } from './profile/ProfileMenu';
import { navigateFromSidebar } from './ConsoleLinks';
import { AgentMascot } from './brand/AgentMascot';
import { Button } from './ui/Button';
import { Alert } from './ui/Alert';
import { IconNewChatOutline16 } from './ui/icons';
import { TriggerPublisherPage } from './ConsolePages';
import type { ConsoleProps } from './ConsoleTypes';
import type { usePublisherClient } from './api/context';
import type { useConsoleAgentAccess } from './resources/consoleAgentAccess';
import { routePath, type AppRoute } from './routing/routes';
import { useContext, useEffect, useLayoutEffect, useRef } from 'react';
import { useDraftAccess } from './agent/useDraftAccess';
import { historyExportFailed, historyExportTimedOut } from './agent/useHistoryExport';
import type { AgentResourceState } from './agent/controller';
import { RouteNavigationContext } from './routing/RouteNavigation';
import { useDocumentTitle } from './ui/useDocumentTitle';
import { invalidateToasts, publishToast, setToastScope } from './state/toasts';

export function useConsoleTitle(route: AppRoute, agentAvailable: boolean) {
  const navigation = useContext(RouteNavigationContext);
  useDocumentTitle(
    route.kind === 'home' || route.kind === 'agent_manager'
      ? 'Agent Manager'
      : route.kind === 'not_found'
        ? 'Page not found'
        : undefined,
    route.kind === 'sandbox' || (route.kind === 'agent' ? agentAvailable : navigation !== undefined)
      ? 'inherit'
      : 'product',
  );
}

export function useConsoleDraftAccess(
  viewerId: string,
  access: ReturnType<typeof useConsoleAgentAccess>,
  agent: AgentResourceState,
  recoveryBlocked?: boolean,
) {
  const { agentAccess, accessUncertain } = access;
  const agentId = access.selectedAgent;
  const deleted =
    agent.status === 'ready' && agent.detail.id === agentId && agent.detail.status === 'deleted';
  useDraftAccess(viewerId, agentId, agentAccess.state, deleted);
  useEffect(() => {
    if (!accessUncertain && agent.status === 'ready') agent.v2?.journal.reconcileDraft();
  }, [accessUncertain, agent, recoveryBlocked]);
}

function useConsoleErrorToast(
  viewerId: string,
  authEpoch: number,
  route: string,
  kind: string,
  failure: string | undefined,
  message: string,
) {
  const previousFailure = useRef<{ failure: string; route: string }>(undefined);
  useLayoutEffect(() => {
    if (!failure) {
      previousFailure.current = undefined;
      return;
    }
    const previous = previousFailure.current;
    if (previous?.failure === failure && previous.route !== route) return;
    previousFailure.current = { failure, route };
    const scope = {
      viewerId,
      authEpoch,
      resource: `console:${kind}:${route}`,
      stateRevision: route,
    };
    setToastScope(scope);
    publishToast({ id: scope.resource, scope, tone: 'error', message });
    return () => invalidateToasts(scope);
  }, [viewerId, authEpoch, route, kind, failure, message]);
}

export function useConsoleFeedback(
  { viewerId, authEpoch, route }: { viewerId: string; authEpoch: number; route: AppRoute },
  error: string | undefined,
) {
  const resource = routePath(route);
  const actionMessage =
    error === historyExportFailed || error === historyExportTimedOut
      ? error
      : 'We couldn’t confirm your request. Check its status before trying again.';
  useConsoleErrorToast(viewerId, authEpoch, resource, 'action', error, actionMessage);
}

export function ConsoleDownloadInterruption({
  notice,
}: {
  readonly notice: ReturnType<typeof useConsoleAgentAccess>['fileDownload']['notice'];
}) {
  if (!notice) return null;
  return (
    <Alert
      tone="error"
      actions={
        <Button size="sm" onClick={notice.dismiss}>
          Dismiss
        </Button>
      }
    >
      Download was interrupted. Try downloading the file again.
    </Alert>
  );
}

export function UnavailableView({
  title,
  reason,
}: {
  readonly title: string;
  /** Why this caller cannot open the view, in words they can act on. */
  readonly reason: string;
}) {
  return (
    <section className="console__empty">
      <h1>{title}</h1>
      <p>{reason}</p>
      <a href="/">Return to Agent Manager</a>
    </section>
  );
}

export function NotFoundView() {
  return (
    <section className="console__empty" aria-labelledby="not-found-title">
      <p className="console__eyebrow">404</p>
      <h1 id="not-found-title">Page not found</h1>
      <a href="/">Return to CMA</a>
    </section>
  );
}

export function WelcomeView({
  heading,
  description,
  onNewAgent,
}: {
  readonly heading: string;
  /** One sentence saying what an Agent is for, on Agent Manager home. */
  readonly description?: string;
  /** Present only when the caller can create an Agent right now. */
  readonly onNewAgent?: () => void;
}) {
  return (
    <section className="console__empty" aria-labelledby="empty-title">
      <AgentMascot visual={{ action: 'ready', label: heading }} size={96} decorative />
      <h1 id="empty-title">{heading}</h1>
      {description === undefined ? null : <p>{description}</p>}
      {onNewAgent === undefined ? null : (
        <div className="console__empty-actions">
          <Button variant="primary" icon={<IconNewChatOutline16 />} onClick={onNewAgent}>
            New agent
          </Button>
        </div>
      )}
    </section>
  );
}

export function consoleManagesTitle(route: AppRoute) {
  if (route.kind === 'document' || route.kind === 'inventory') return 'initial';
  return route.kind !== 'agent' && route.kind !== 'sandbox';
}

export function ConsolePublisherView({
  publisher,
  user,
  route,
  onNavigate,
}: Pick<ConsoleProps, 'user' | 'onNavigate'> & {
  publisher: ReturnType<typeof usePublisherClient>;
  route: Extract<AppRoute, { kind: 'triggers' | 'trigger' | 'trigger_embed' }>;
}) {
  if (!publisher || user.visitor || !user.capabilities.includes('publish_triggers'))
    return (
      <UnavailableView
        title="Publishing unavailable"
        reason="Your account cannot publish Trigger links. Ask your CMA administrator for publishing access."
      />
    );
  return (
    <TriggerPublisherPage
      client={publisher}
      owner={user.id}
      triggerId={route.kind === 'triggers' ? undefined : route.triggerId}
      view={route.kind === 'trigger_embed' ? 'embed' : 'wizard'}
      onNavigate={onNavigate}
    />
  );
}

export function consoleAccount(
  user: ConsoleProps['user'],
  collapsed: boolean,
  onSignOut: ConsoleProps['onSignOut'],
  onNavigate: ConsoleProps['onNavigate'],
  onSidebarNavigate: Parameters<typeof navigateFromSidebar>[1],
) {
  return (
    <ProfileMenu
      user={user}
      collapsed={collapsed}
      onSignOut={onSignOut}
      onNavigate={navigateFromSidebar(onNavigate, onSidebarNavigate)}
    />
  );
}
