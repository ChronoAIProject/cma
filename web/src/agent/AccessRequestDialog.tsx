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
import { REQUIRED_AGENT_SCOPES } from './requiredScopes';
import {
  AgentAccessError,
  approvedConnectionTarget,
  validAccessServices,
  type AgentAccessRequest,
  type GithubConnectionApproval,
} from './accessRequests';
import { loadAccessDecision, saveAccessDecision } from './accessDecisionStorage';
import type { SandboxStatus } from '../api/types';
import { useScopeConnections } from './scopeConnections';
import {
  AccessReachStatus,
  AccessRequestPresentation,
  AccessScopeReview,
  AdditionalAccessServices,
  LegacyConnectionStatus,
  type AccessReview,
} from './AccessRequestPresentation';
import {
  accessServiceScope,
  approvedServiceScope,
  catalogDecision,
  type ApprovalEvidence,
} from './accessPresentation';
import { AccessApprovalSaved } from './AccessApprovalSaved';
import type { AccessApprovalResume } from './accessApprovalEnvironment';
import type { ApprovalSubmission } from './AgentAccessRequests';
const unconfirmedGrants: readonly string[] = [];
export function AccessRequestDialog({
  open,
  request,
  owner,
  granted,
  confirmedGrants = unconfirmedGrants,
  verifyReach,
  sandboxStatus,
  sandboxId,
  resume,
  onApprovalSubmission,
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
  readonly sandboxId?: string;
  readonly resume?: AccessApprovalResume;
  readonly onApprovalSubmission: (phase: ApprovalSubmission | undefined) => void;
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
  const currentSource = open && request.status === 'pending' ? source : undefined;
  const catalog = usePickerServices(currentSource, 'requestable', request.agent_id);
  const listing = source?.listRequestableServices
    ? catalogDecision(catalog.catalog, request, confirmedGrants)
    : 'unsupported';
  const scope = accessServiceScope({
    proposed: services,
    requested: intent ? [] : request.services,
    confirmedGrants,
    catalog: catalog.data,
    reviewGithubConnection: approval !== undefined,
  });
  const catalogAllowsApproval = listing === 'listed' || listing === 'unsupported';
  const scopeAllowsApproval = catalogAllowsApproval && !scope.unnamedAddition;
  const submittedScope = useRef<ApprovalEvidence>(undefined);
  const [approvedScope, setApprovedScope] = useState<NonNullable<ApprovalEvidence>>();
  const decisionGithubId = intent?.githubConnection?.user_service_id;
  const applying = request.status === 'connecting' || request.status === 'applying';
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
    request.status === 'pending' && (approval || decisionGithubId) ? owner : undefined,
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
  const connectionTarget = approvedConnectionTarget(request);
  if (connected && (!open || !connectionTarget)) setConnected(false);
  const canApprove =
    scopeAllowsApproval &&
    !awaitingCurrentBinding &&
    preflight.ready &&
    (!approval || !!selectedGithub);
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
      (action === 'approve' && !intent && !canApprove)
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
      if (selected.action === 'approve') onApprovalSubmission('saving');
    } catch {
      setStorageFailed(true);
      setError(
        'The access decision could not be saved. Restore browser session storage before retrying.',
      );
      return;
    }
    if (selected.action === 'approve' && !intent) {
      const id = selected.githubConnection?.user_service_id;
      const changed =
        approval !== undefined && id !== undefined && id !== approval.current_user_service_id;
      const report = githubReport.report;
      const label =
        report.kind === 'available'
          ? report.rows.find((row) => row.id === id)?.label.trim()
          : undefined;
      submittedScope.current = {
        key: selected.key,
        sandboxId,
        scope: approvedServiceScope(
          { proposed: selected.services, confirmedGrants, catalog: catalog.data },
          changed ? { label } : undefined,
        ),
      };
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
      if (submittedScope.current?.key === selected.key) {
        setApprovedScope(submittedScope.current);
        submittedScope.current = undefined;
      }
      onUpdate(value);
      if (selected.action === 'approve') onApprovalSubmission(undefined);
      onRefresh();
    } catch (cause) {
      if (selected.action === 'approve') onApprovalSubmission('unconfirmed');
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
              onApprovalSubmission(undefined);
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
  const reachStatus = <AccessReachStatus checking={checkingReach} notice={reachNotice} />;
  if (!open) return null;
  if (preparingConnections && request.status === 'pending')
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
  if (connectionTarget && !connected)
    return (
      <ConnectionWizard
        target={connectionTarget}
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
  if (applying || request.status === 'failed') {
    return (
      <AccessApprovalSaved
        sandboxStatus={sandboxStatus}
        scope={approvedScope?.sandboxId === sandboxId ? approvedScope?.scope : undefined}
        failure={
          request.status === 'failed'
            ? { needsNewRequest: request.error === 'access_update_cannot_continue' }
            : undefined
        }
        resume={resume}
        onClose={onClose}
        getReturnFocus={getReturnFocus}
      />
    );
  }
  if (request.status !== 'pending') return null;
  if (listing !== 'unsupported' && !approval) {
    let review: AccessReview;
    if (saved.error || storageFailed) review = { kind: 'storage' };
    else if (intent) review = { kind: pending ? 'saving' : 'uncertain', choice: intent.action };
    else if (listing === 'unlisted' || (listing === 'listed' && scope.unnamedAddition))
      review = { kind: 'unlisted', message: scope.missingServices?.message };
    else if (listing === 'unavailable' || preflight.error) review = { kind: 'unavailable' };
    else if (listing === 'checking' || preflight.checking) review = { kind: 'checking' };
    else if (preflight.needsConnection) review = { kind: 'connect' };
    else review = { kind: 'approve', allowed: preflight.ready && !checkingReach };
    return (
      <AccessRequestPresentation
        review={review}
        scope={scope}
        onClose={() => {
          if (intent?.action === 'approve' && !pending) onApprovalSubmission('unconfirmed');
          onClose();
        }}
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
      title={scope.missingServices?.title ?? 'Agent key access'}
      description={scope.missingServices?.message}
      onClose={onClose}
      dismissible={!pending}
      focusHeadingOnOpen={pending}
      recoverFocusOnContentChange
      getReturnFocus={getReturnFocus}
      footer={
        <>
          <Button
            disabled={pending || !!intent || !!saved.error}
            onClick={() => void decide('deny')}
          >
            Deny
          </Button>
          <Button
            variant="primary"
            disabled={pending || !!saved.error || (!intent && !canApprove)}
            onClick={() => void decide('approve')}
          >
            {decision.isPending ? 'Saving decision…' : intent ? 'Retry access decision' : 'Approve'}
          </Button>
        </>
      }
    >
      {!scope.missingServices && <p>Your Agent requested service access to continue its task.</p>}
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
          ) : (
            <p>
              Approving GitHub service access does not change the selected connection or add GitHub
              permissions.
            </p>
          )}
          {owner && (approval || decisionGithubId) ? (
            <GitHubConnectionCard
              owner={owner}
              target={githubInventoryTarget}
              connectionReport={githubReport}
              currentId={approval?.current_user_service_id ?? null}
              decision={decisionGithubId ? { kind: 'confirming', id: decisionGithubId } : undefined}
              selection={
                approval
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
      <AccessScopeReview scope={scope} />
      {reachStatus}
      {scope.unnamedAddition && !scope.missingServices && !catalog.loading ? (
        <AsyncStatus as="p" live="polite">
          Service names could not be verified.
        </AsyncStatus>
      ) : null}
      {intent || saved.error ? null : (
        <details>
          <summary>Add services</summary>
          <AdditionalAccessServices
            catalog={source}
            agentId={request.agent_id}
            excluded={fixedServices}
            value={extras}
            onChange={(value) => {
              setSelection(undefined);
              setExtras(value);
            }}
            disabled={pending}
          />
        </details>
      )}
      <LegacyConnectionStatus
        preflight={preflight}
        onConnect={() => setPreparingConnections(true)}
      />
      {saved.error ? <p role="alert">{saved.error}</p> : null}
      {error ? <p role="alert">{error}</p> : null}
    </Modal>
  );
}
