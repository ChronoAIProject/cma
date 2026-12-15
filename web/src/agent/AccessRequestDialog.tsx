import { AsyncStatus } from '../ui/AsyncStatus';
import { useLayoutEffect, useMemo, useRef, useState } from 'react';
import { useProfileViewsClient } from '../api/context';
import { usePickerServices } from '../data/profiles/pickers';
import { useAgentAccessDecision } from '../data/agentAuxiliary/accessDecision';
import { ConnectionWizard } from '../connections/ConnectionWizard';
import { GitHubConnectionCard } from '../connections/GithubConnectionCard';
import { canSelectGitHubGrant } from '../connections/githubConnectionPresenter';
import { useGithubConnectionReport } from '../connections/useGithubConnectionReport';
import { Button } from '../ui/Button';
import { Modal } from '../ui/Modal';
import { ServicePicker } from '../profiles/pickers/ServicePicker';
import { REQUIRED_AGENT_SCOPES } from './requiredScopes';
import {
  AgentAccessError,
  validAccessServices,
  type AgentAccessRequest,
  type GithubConnectionApproval,
} from './accessRequests';
import { loadAccessDecision, saveAccessDecision } from './accessDecisionStorage';
import type { SandboxStatus } from '../api/types';
import { useScopeConnections } from './scopeConnections';
import {
  AccessRequestPresentation,
  AccessScopeReview,
  type AccessReview,
} from './AccessRequestPresentation';
import { accessServiceScope, catalogDecision } from './accessPresentation';

const unconfirmedGrants: readonly string[] = [];

export function AccessRequestDialog({
  open,
  request,
  owner,
  granted,
  confirmedGrants = unconfirmedGrants,
  verifyReach,
  sandboxStatus,
  onUpdate,
  onRefresh,
  onClose,
  getReturnFocus,
}: {
  readonly open: boolean;
  readonly request: AgentAccessRequest;
  readonly owner?: string;
  readonly granted: readonly string[];
  readonly confirmedGrants?: readonly string[];
  readonly verifyReach: () => {
    readonly result: Promise<boolean>;
    readonly cancel: () => void;
    readonly cancelled: boolean;
  };
  readonly sandboxStatus?: SandboxStatus;
  readonly onUpdate: (request: AgentAccessRequest) => void;
  readonly onRefresh: () => void;
  readonly onClose: () => void;
  readonly getReturnFocus: () => HTMLElement | null;
}) {
  const [saved, setSaved] = useState(() => loadAccessDecision(owner, request.agent_id, request.id));
  const [storageFailed, setStorageFailed] = useState(false);
  const intent = saved.intent;
  const [extras, setExtras] = useState<readonly string[]>([]);
  const fixedServices = useMemo(
    () => [...new Set([...REQUIRED_AGENT_SCOPES, ...granted, ...request.services])],
    [granted, request.services],
  );
  const services = useMemo(
    () => intent?.services ?? [...new Set([...fixedServices, ...extras])],
    [intent, fixedServices, extras],
  );
  const [error, setError] = useState<string>();
  const [reachNotice, setReachNotice] = useState<string>();
  const [checkingReach, setCheckingReach] = useState(false);
  const reachCheck = useRef<ReturnType<typeof verifyReach>>(undefined);
  const active = useRef(false);
  const decision = useAgentAccessDecision();
  const pending = decision.isPending || checkingReach;
  const [connected, setConnected] = useState(false);
  const [preparingConnections, setPreparingConnections] = useState(false);
  const [showGitHubConnections, setShowGitHubConnections] = useState(false);
  const [selection, setSelection] = useState<GithubConnectionApproval>();
  const approval = request.github_approval;
  const source = useProfileViewsClient()?.authoring;
  const catalog = usePickerServices(
    open && request.status === 'pending' ? source : undefined,
    'requestable',
    request.agent_id,
  );
  const listing = source?.listRequestableServices
    ? catalogDecision(catalog.catalog, request, confirmedGrants)
    : 'unsupported';
  const scope = accessServiceScope({
    proposed: services,
    confirmedGrants,
    catalog: catalog.data,
    reviewGithubConnection: approval !== undefined,
  });
  const catalogAllowsApproval = listing === 'listed' || listing === 'unsupported';
  const scopeAllowsApproval = catalogAllowsApproval && !scope.unnamedAddition;
  const [approvedGithubId, setApprovedGithubId] = useState<string>();
  const decisionGithubId = intent?.githubConnection?.user_service_id;
  const applying = request.status === 'connecting' || request.status === 'applying';
  const pendingGithubId = applying ? approvedGithubId : undefined;
  const [refusedBinding, setRefusedBinding] = useState<GithubConnectionApproval>();
  const awaitingCurrentBinding =
    refusedBinding !== undefined &&
    (!approval ||
      (refusedBinding.sandbox_id === approval.sandbox_id &&
        refusedBinding.scope_revision === approval.scope_revision &&
        refusedBinding.credential_generation === approval.credential_generation));
  const githubInventoryTarget = useMemo(
    () => ({ type: 'agent_service_access' as const, id: request.agent_id, services }),
    [request.agent_id, services],
  );
  const githubReport = useGithubConnectionReport(
    approval || pendingGithubId || decisionGithubId ? owner : undefined,
    githubInventoryTarget,
  );
  const selectedGithub =
    !awaitingCurrentBinding &&
    selection &&
    approval &&
    selection.sandbox_id === approval.sandbox_id &&
    selection.scope_revision === approval.scope_revision &&
    selection.credential_generation === approval.credential_generation &&
    canSelectGitHubGrant(githubReport.report, selection.user_service_id)
      ? selection
      : undefined;
  const preflight = useScopeConnections(
    request.agent_id,
    owner,
    approval ? services.filter((service) => service !== 'api-github') : services,
    open && request.status === 'pending' && !intent && scopeAllowsApproval,
  );
  const connectionTargetId =
    request.status === 'connecting' || request.status === 'applying'
      ? request.connection?.target.id
      : undefined;
  useLayoutEffect(
    () => () => reachCheck.current?.cancel(),
    [
      open,
      request.status,
      services,
      confirmedGrants,
      selectedGithub,
      scopeAllowsApproval,
      preflight.ready,
    ],
  );
  const decide = async (action: 'approve' | 'deny') => {
    if (
      active.current ||
      saved.error ||
      storageFailed ||
      request.status !== 'pending' ||
      (action === 'approve' &&
        !intent &&
        (!scopeAllowsApproval ||
          awaitingCurrentBinding ||
          !preflight.ready ||
          (approval && !selectedGithub)))
    )
      return;
    const selected = intent ?? {
      key: crypto.randomUUID(),
      action,
      services: action === 'approve' ? services : [],
      githubConnection: action === 'approve' ? selectedGithub : undefined,
    };
    if (selected.action === 'approve' && !validAccessServices(selected.services)) {
      setError('Choose up to 32 services. Existing Sandbox access must remain included.');
      return;
    }
    if (action === 'approve' && !intent) {
      const check = verifyReach();
      reachCheck.current = check;
      active.current = true;
      setCheckingReach(true);
      setReachNotice(undefined);
      try {
        const unchanged = await check.result;
        if (check.cancelled) return;
        if (!unchanged) {
          setReachNotice('Access changed. Review the services and approve again.');
          return;
        }
      } catch {
        if (!check.cancelled) setReachNotice('Couldn’t verify service access. Try again.');
        return;
      } finally {
        reachCheck.current = undefined;
        active.current = false;
        setCheckingReach(false);
      }
    }
    try {
      saveAccessDecision(owner, request.agent_id, request.id, selected);
      setSaved({ intent: selected });
    } catch {
      setStorageFailed(true);
      setError(
        'The access decision could not be saved. Restore browser session storage before retrying.',
      );
      return;
    }
    active.current = true;
    setError(undefined);
    try {
      const value = await decision.run(
        {
          agentId: request.agent_id,
          requestId: request.id,
          action: selected.action,
          services: selected.services,
          githubConnection: selected.githubConnection,
        },
        selected.key,
      );
      saveAccessDecision(owner, request.agent_id, request.id);
      setSaved({});
      setApprovedGithubId(selected.githubConnection?.user_service_id);
      if (selected.githubConnection) githubReport.refresh();
      if (selected.action === 'approve' && preflight.ready) setConnected(true);
      onUpdate(value);
      onRefresh();
    } catch (cause) {
      if (!(cause instanceof DOMException && cause.name === 'AbortError')) {
        if (cause instanceof AgentAccessError && cause.status === 409) {
          if (cause.code === 'agent_access_stale_github_approval' && selected.githubConnection) {
            // The transaction refused before saving the decision. Unlock only
            // this exact intent, and require a fresh choice on current context.
            try {
              saveAccessDecision(owner, request.agent_id, request.id);
              setSaved({});
              setSelection(undefined);
              setRefusedBinding(selected.githubConnection);
            } catch {
              setStorageFailed(true);
              setError(
                'The saved decision could not be cleared. Restore browser session storage before retrying.',
              );
              return;
            }
          }
          // A generic conflict may represent a different committed decision.
          // Keep its exact retry intent while refreshing the durable request.
          onRefresh();
        }
        setError(
          cause instanceof Error
            ? cause.message
            : 'The decision could not be confirmed. Retry the same request.',
        );
      }
    } finally {
      active.current = false;
    }
  };
  const reachStatus =
    checkingReach || reachNotice ? (
      <AsyncStatus as="p" live="polite">
        {checkingReach ? 'Checking current access…' : reachNotice}
      </AsyncStatus>
    ) : null;
  if (!open) return null;
  if (preparingConnections)
    return (
      <ConnectionWizard
        target={preflight.target}
        expectedOwner={owner}
        presentation="dialog"
        dialogTitle="Connect Agent services"
        onCancel={() => setPreparingConnections(false)}
        onReady={(report) => {
          preflight.connected(report);
          setPreparingConnections(false);
        }}
      />
    );
  if (connectionTargetId && request.connection && !connected)
    return (
      <ConnectionWizard
        target={request.connection.target}
        expectedOwner={owner}
        presentation="dialog"
        dialogTitle="Connect Agent services"
        onCancel={onClose}
        onReady={() => {
          setConnected(true);
          onRefresh();
        }}
      />
    );
  if (request.status === 'pending' && listing !== 'unsupported' && !approval) {
    let review: AccessReview;
    if (saved.error || storageFailed) review = { kind: 'storage' };
    else if (intent) review = { kind: pending ? 'saving' : 'uncertain', choice: intent.action };
    else if (listing === 'unlisted' || (listing === 'listed' && scope.unnamedAddition))
      review = { kind: 'unlisted' };
    else if (listing === 'unavailable' || preflight.error) review = { kind: 'unavailable' };
    else if (listing === 'checking' || preflight.checking) review = { kind: 'checking' };
    else if (preflight.needsConnection) review = { kind: 'connect' };
    else review = { kind: 'approve', allowed: preflight.ready && !checkingReach };
    return (
      <AccessRequestPresentation
        review={review}
        scope={scope}
        onClose={onClose}
        getReturnFocus={getReturnFocus}
        onConnect={() => setPreparingConnections(true)}
        onRetry={listing === 'unavailable' ? catalog.retry : preflight.retry}
        onDecide={(choice) => void decide(choice)}
      >
        {reachStatus}
      </AccessRequestPresentation>
    );
  }
  return (
    <Modal
      open
      title="Agent key access"
      onClose={onClose}
      dismissible={!pending}
      focusHeadingOnOpen={pending}
      recoverFocusOnContentChange
      getReturnFocus={getReturnFocus}
      footer={
        request.status === 'pending' ? (
          <>
            <Button
              disabled={pending || !!intent || !!saved.error}
              onClick={() => void decide('deny')}
            >
              Deny
            </Button>
            <Button
              variant="primary"
              disabled={
                pending ||
                !!saved.error ||
                (!intent &&
                  (!scopeAllowsApproval ||
                    awaitingCurrentBinding ||
                    !preflight.ready ||
                    (approval !== undefined && !selectedGithub)))
              }
              onClick={() => void decide('approve')}
            >
              {decision.isPending
                ? 'Saving decision…'
                : intent
                  ? 'Retry access decision'
                  : 'Approve'}
            </Button>
          </>
        ) : (
          <Button onClick={onClose}>Close</Button>
        )
      }
    >
      <p>Your Agent requested service access to continue its task.</p>
      <p>
        Approving updates service access without restarting this Sandbox or interrupting its Agents.
        If the Sandbox is already paused, the request waits until you resume it.
      </p>
      {request.services.includes('api-github') ? (
        <>
          {approval ? (
            <>
              <p>
                Use this GitHub connection for all Agents sharing access in Sandbox{' '}
                {approval.sandbox_name}.
              </p>
              {approval.other_agents.length > 0 ? (
                <>
                  <p>Other Agents sharing this credential</p>
                  <ul>
                    {approval.other_agents.map((id) => (
                      <li key={id}>{id}</li>
                    ))}
                  </ul>
                </>
              ) : null}
            </>
          ) : request.status === 'pending' ? (
            <p>
              Approving GitHub service access does not change the selected connection or add GitHub
              permissions.
            </p>
          ) : null}
          {owner && (approval || pendingGithubId || decisionGithubId) ? (
            <GitHubConnectionCard
              owner={owner}
              target={githubInventoryTarget}
              connectionReport={githubReport}
              currentId={approval?.current_user_service_id ?? null}
              decision={
                pendingGithubId
                  ? { kind: 'applying', id: pendingGithubId }
                  : decisionGithubId
                    ? { kind: 'confirming', id: decisionGithubId }
                    : undefined
              }
              selection={
                approval && request.status === 'pending'
                  ? {
                      id: intent ? undefined : selectedGithub?.user_service_id,
                      disabled: pending || !!intent || !!saved.error || awaitingCurrentBinding,
                      onRefresh: () => setSelection(undefined),
                      onSelect: (id) =>
                        setSelection({
                          sandbox_id: approval.sandbox_id,
                          user_service_id: id,
                          scope_revision: approval.scope_revision,
                          credential_generation: approval.credential_generation,
                        }),
                    }
                  : undefined
              }
            />
          ) : owner && services.includes('api-github') ? (
            <>
              <Button
                size="sm"
                aria-expanded={showGitHubConnections}
                onClick={() => setShowGitHubConnections((show) => !show)}
              >
                {showGitHubConnections ? 'Hide GitHub connections' : 'Manage GitHub connections'}
              </Button>
              {showGitHubConnections ? (
                <GitHubConnectionCard owner={owner} target={preflight.target} currentId={null} />
              ) : null}
            </>
          ) : null}
        </>
      ) : null}
      {request.status === 'pending' ? (
        <>
          <AccessScopeReview scope={scope} />
          {reachStatus}
          {scope.unnamedAddition && !catalog.loading ? (
            <p role="status">Service names could not be verified.</p>
          ) : null}
          {intent || saved.error ? null : (
            <details>
              <summary>Add services</summary>
              <ServicePicker
                catalog={source}
                catalogView="requestable"
                catalogScope={request.agent_id}
                excluded={fixedServices}
                value={extras.filter((id) => !fixedServices.includes(id))}
                onChange={(value) => {
                  setSelection(undefined);
                  setExtras(value);
                }}
                help="Choose additional services for this task."
                disabled={pending}
              />
            </details>
          )}
        </>
      ) : null}
      {request.status === 'connecting' || request.status === 'applying' ? (
        <AsyncStatus as="p" live="polite">
          {sandboxStatus === 'paused'
            ? 'The Sandbox is paused. Your approval is saved; CMA will notify the Agent after the Sandbox is running and the updated key is verified.'
            : sandboxStatus === 'pausing'
              ? 'Waiting for the Sandbox to finish pausing before continuing the access update.'
              : 'Verifying the updated Agent key in the runtime. The original Agent will be notified automatically after verification.'}
        </AsyncStatus>
      ) : null}
      {request.status === 'failed' ? (
        <p role="alert">
          {request.error === 'access_update_cannot_continue'
            ? 'This access update could not be completed. Ask the Agent to create a new access request. Repeating this failed request does not restart it.'
            : (request.error ??
              'Access could not be applied. The Agent has not been notified that access is ready.')}
        </p>
      ) : null}
      {connectionTargetId && connected && request.connection ? (
        <Button onClick={() => setConnected(false)}>Review service connections</Button>
      ) : null}
      {preflight.checking ? (
        <AsyncStatus as="p" live="polite">
          Checking service connections…
        </AsyncStatus>
      ) : null}
      {preflight.needsConnection ? (
        <>
          <p>Connect the selected services before approving access.</p>
          <Button onClick={() => setPreparingConnections(true)}>Connect services</Button>
        </>
      ) : null}
      {preflight.error ? (
        <>
          <p role="alert">{preflight.error}</p>
          <Button onClick={preflight.retry}>Retry connection check</Button>
        </>
      ) : null}
      {saved.error ? <p role="alert">{saved.error}</p> : null}
      {error ? <p role="alert">{error}</p> : null}
    </Modal>
  );
}
