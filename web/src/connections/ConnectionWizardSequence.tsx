import { use, useEffect, useEffectEvent, useRef, useState } from 'react';
import {
  navigateToServiceAuthorization,
  startServiceAuthorization,
} from '../auth/serviceAuthorization';
import { focusPopup } from '../ui/focus/focusElement';
import { savedConnection, saveLegacyConnection } from '../state/connections';
import { createRequestCancellation } from '@cma/client';
import { resourceScopeId, useResourceAuthority } from '../data/resourceQuery';
import { useReadRuntime } from '../data/readScheduler';
import { useBootstrapMutation } from '../data/bootstrapMutation';
import { watchConnectionChecks, type ConnectionEvidence } from '../data/connections/transientRead';
import { ConnectionWizardContent } from './ConnectionWizardContent';
import {
  connectionClient,
  connectionUrl,
  isTerminalConnectionFailure,
  subscriptionService,
  type ConnectionClient,
  type ConnectionReport,
  type StartedConnection,
} from './client';
import { ConnectionIntentRecovery } from './intentRecovery';
import { needsManualGitHubRepair } from './RepositoryConnectionRepair';
import { OtherAccount } from './otherAccount';
import { rememberSameTabReturn } from './sameTabReturn';
import { POLL_MS, type useConnectionRetry } from './connectionRetry';
import type { WizardProps } from './ConnectionWizard.types';
export function ConnectionWizardSequence({
  retryFloor,
  target,
  onReady,
  onCancel,
  onRetry,
  onRecoverySelected,
  forceSubscription = false,
  expectedOwner,
  repositoryRecovery = false,
  presentation = 'inline',
  openWhileChecking = false,
  onDialogOpen,
  dialogTitle = 'Connect required services',
  description = 'CMA checks the required connections automatically.',
  client = connectionClient,
}: WizardProps & {
  readonly openWhileChecking?: boolean;
  readonly onDialogOpen?: () => void;
  readonly onRetry: () => void;
  readonly onRecoverySelected: () => void;
  readonly retryFloor: ReturnType<typeof useConnectionRetry>;
}) {
  const key = JSON.stringify(target);
  const readRuntime = useReadRuntime();
  const { subject, epoch, enabled } = useResourceAuthority();
  const viewer = subject ?? expectedOwner ?? null;
  const publicBootstrap = viewer === null && target.type === 'launch';
  const canCheck = publicBootstrap || (enabled && (!subject || subject === expectedOwner));
  const policy = JSON.stringify({ forceSubscription, repositoryRecovery });
  const identity = JSON.stringify([viewer, epoch, key, resourceScopeId(client), policy]);
  const check = useEffectEvent(
    (active: Parameters<ConnectionClient['check']>[1], signal: AbortSignal) =>
      client.check(target, active, signal),
  );
  const recoveryEnabled = import.meta.env.VITE_CONNECTION_INTENT_RECOVERY_ENABLED === 'true';
  const [intentRecovery] = useState(
    () => new ConnectionIntentRecovery(`${key}:${forceSubscription}`, recoveryEnabled),
  );
  const [report, setReport] = useState<ConnectionReport>();
  const [handoff, setHandoff] = useState<StartedConnection>();
  const [running, setRunning] = useState(false);
  const startSession = useBootstrapMutation<StartedConnection>();
  const authorizeService = useBootstrapMutation<string>();
  const busy = startSession.isPending || authorizeService.isPending;
  const [blocked, setBlocked] = useState(false);
  const [error, setError] = useState<string>();
  const [terminalError, setTerminalError] = useState(false);
  const [done, setDone] = useState(false);
  const popup = useRef<Window | null>(null);
  const live = useRef(false);
  const starting = useRef(false);
  const completed = useRef(false);
  const forceDone = useRef(!forceSubscription);
  const ready = useEffectEvent(onReady);
  const endPage = use(OtherAccount);
  const otherAccount = useEffectEvent(() => endPage?.());
  const owner = useRef<string | undefined>(expectedOwner);
  const attempt = useRef<StartedConnection | undefined>(undefined);
  const sequence = useRef(false);
  const generation = useRef(0);
  const cancelled = useRef(false);
  const recovery = useRef<AbortController | null>(null);
  const recoveryPopup = useRef<Window | null>(null);
  const persist = (value: StartedConnection | undefined) => {
    attempt.current = value;
    if (live.current) setHandoff(value);
    if (!recoveryEnabled || value === undefined) saveLegacyConnection(key, value);
  };

  const openPopup = () => {
    if (popup.current === null || popup.current.closed) {
      popup.current = window.open(
        'about:blank',
        'cma-service-connections',
        'popup,width=580,height=760',
      );
      if (popup.current !== null) popup.current.opener = null;
    }
    setBlocked(popup.current === null || popup.current.closed);
  };

  const navigatePopup = (url: string) => {
    try {
      if (popup.current !== null && !popup.current.closed) {
        popup.current.location.href = url;
        focusPopup(popup.current);
        setBlocked(false);
      } else setBlocked(true);
    } catch {
      setBlocked(true);
    }
  };

  const startNext = async (current: ConnectionReport) => {
    if (starting.current || !sequence.current || !live.current) return;
    if (repositoryRecovery && needsManualGitHubRepair(current)) return;
    const next =
      current.services.find((row) => row.service === intentRecovery.pending?.service_id) ??
      current.services.find(
        (row) =>
          row.state !== 'satisfied' || (!forceDone.current && row.service === subscriptionService),
      );
    if (next === undefined) return;
    starting.current = true;
    const epoch = generation.current;
    setError(undefined);
    try {
      const prepared = intentRecovery.prepare(
        next.service,
        !forceDone.current && next.service === subscriptionService,
      );
      const pending = { service_id: prepared.service_id, intent_id: prepared.intent_id };
      const created = await startSession.mutateAsync(() => {
        if (!live.current || epoch !== generation.current || cancelled.current)
          throw new DOMException('Connection cancelled.', 'AbortError');
        // A late receipt must stay observable so cancellation can reach the server intent.
        return client.start(target, pending, prepared.force);
      });
      if (!live.current || epoch !== generation.current || cancelled.current) {
        void client.cancel(target, created).catch(() => undefined);
        return;
      }
      if (created.owner && created.owner !== current.owner) endPage?.();
      if (
        created.owner !== current.owner ||
        created.service_id !== pending.service_id ||
        created.intent_id !== pending.intent_id
      )
        throw new Error('Account changed. Reopen this connection step to continue.');
      const url = connectionUrl(created.hosted_url);
      if (url === undefined || !Number.isFinite(Date.parse(created.expires_at)))
        throw new Error('The sign-in link is unavailable. Please try again.');
      intentRecovery.acknowledge({ ...created, hosted_url: url });
      persist({ ...created, hosted_url: url });
      navigatePopup(url);
    } catch (cause) {
      if (!live.current || epoch !== generation.current) return;
      try {
        intentRecovery.interrupt(false);
      } catch {
        /* Keep the in-memory fence on storage failure. */
      }
      sequence.current = false;
      setRunning(false);
      setError(
        cause instanceof Error ? cause.message : 'Sign-in could not start. Please try again.',
      );
    } finally {
      if (epoch === generation.current) starting.current = false;
    }
  };

  const cancelConnection = (mode: 'cancel' | 'repair', saved?: StartedConnection) => {
    generation.current += 1;
    cancelled.current = true;
    starting.current = false;
    recovery.current?.abort();
    recovery.current = null;
    recoveryPopup.current?.close();
    recoveryPopup.current = null;
    startSession.reset();
    authorizeService.reset();
    sequence.current = false;
    setRunning(false);
    const active = attempt.current ?? intentRecovery.pending ?? saved;
    if (active !== undefined) void client.cancel(target, active).catch(() => undefined);
    try {
      intentRecovery.interrupt(true, mode === 'cancel');
    } catch {
      /* Cancellation remains fenced in memory. */
    }
    persist(undefined);
    popup.current?.close();
    popup.current = null;
  };
  useEffect(() => {
    if (!canCheck || terminalError) return;
    live.current = true;
    generation.current += 1;
    cancelled.current = false;
    starting.current = false;
    sequence.current = false;
    attempt.current = undefined;
    completed.current = false;
    forceDone.current = !forceSubscription;
    owner.current = expectedOwner;
    let saved = savedConnection(key, recoveryEnabled);
    let verifyImmediately = false;
    const showFailure = (cause: unknown) => {
      const terminal = isTerminalConnectionFailure(cause);
      if (terminal || recoveryEnabled) setReport(undefined);
      setTerminalError(terminal);
      retryFloor.record(cause);
      setError(
        cause instanceof Error
          ? cause.message
          : 'The connection could not be verified. Please try again.',
      );
    };
    const apply = (evidence: ConnectionEvidence) => {
      if (cancelled.current || completed.current || recovery.current !== null) return;
      if (evidence.kind === 'failure') {
        showFailure(evidence.cause);
        return;
      }
      const { result, intentId } = evidence;
      const active = attempt.current ?? intentRecovery.pending;
      if (active?.intent_id !== intentId) return;
      try {
        if (owner.current !== undefined && result.owner !== owner.current) {
          if (result.owner) otherAccount();
          throw new Error('Your CMA account changed. Reopen this connection step to continue.');
        }
        owner.current = result.owner;
        intentRecovery.bind(result, forceSubscription ? undefined : saved);
        if (repositoryRecovery && needsManualGitHubRepair(result)) {
          onRecoverySelected();
          cancelConnection('repair', saved?.owner === result.owner ? saved : undefined);
          setReport(result);
          return;
        }
        if (recoveryEnabled) {
          if (saved !== undefined && intentRecovery.pending === undefined) persist(undefined);
          saved = undefined;
        }
        if (recoveryEnabled && active === undefined && intentRecovery.pending !== undefined) {
          persist(intentRecovery.pending.started);
          sequence.current = !intentRecovery.needsResume;
          setRunning(sequence.current);
          setReport(result);
          verifyImmediately = true;
          return;
        }
        if (saved !== undefined) {
          const restore =
            saved.owner === result.owner &&
            result.services.some((row) => row.service === saved?.service_id);
          if (restore) {
            persist(saved);
            sequence.current = true;
            setRunning(true);
            setBlocked(true);
          } else persist(undefined);
          saved = undefined;
          if (restore) {
            setReport(result);
            verifyImmediately = true;
            return;
          }
        }
        if (starting.current) return;
        setError(undefined);
        setTerminalError(false);
        setReport(result);
        const current = attempt.current ?? intentRecovery.pending;
        if (current !== undefined) {
          const row = result.services.find((row) => row.service === current.service_id);
          const started = attempt.current;
          const terminal = ['expired', 'cancelled', 'failed'].includes(result.active_state ?? '');
          const expired = started !== undefined && Date.parse(started.expires_at) <= Date.now();
          if (
            recoveryEnabled &&
            (terminal ||
              (expired && result.active_state !== 'pending' && result.active_state !== 'satisfied'))
          ) {
            sequence.current = false;
            setRunning(false);
            intentRecovery.interrupt(true);
            persist(undefined);
            setError('This sign-in did not finish. Connect again to retry.');
          } else if (
            row?.state === 'satisfied' &&
            (!recoveryEnabled || result.active_state !== 'pending')
          ) {
            if (current.service_id === subscriptionService) forceDone.current = true;
            intentRecovery.settle();
            persist(undefined);
          } else if (!recoveryEnabled && (expired || terminal)) {
            sequence.current = false;
            setRunning(false);
            persist(undefined);
            setError(
              'This sign-in did not finish. Connect again to retry. For ChatGPT subscription sign-in, enable device-code login in your ChatGPT security settings if prompted.',
            );
          }
        }
        if (
          result.ready &&
          forceDone.current &&
          attempt.current === undefined &&
          intentRecovery.pending === undefined &&
          !intentRecovery.needsResume
        ) {
          completed.current = true;
          setDone(true);
          sequence.current = false;
          setRunning(false);
          popup.current?.close();
          ready(result);
          return;
        }
        if (
          sequence.current &&
          attempt.current === undefined &&
          intentRecovery.pending === undefined
        )
          void startNext(result);
        if (attempt.current !== undefined && (popup.current === null || popup.current.closed))
          setBlocked(true);
      } catch (cause) {
        showFailure(cause);
      }
    };
    const checks = watchConnectionChecks({
      runtime: readRuntime,
      identity: [
        viewer,
        epoch,
        publicBootstrap ? 'auth' : 'manager',
        publicBootstrap ? 'account' : 'connection',
        key,
        'connection-readiness',
        identity,
      ],
      retry: retryFloor,
      terminal: isTerminalConnectionFailure,
      active: () => attempt.current ?? intentRecovery.pending,
      held: () => recovery.current !== null,
      check,
      next: (result, active) => {
        const delay = verifyImmediately ? 0 : POLL_MS;
        verifyImmediately = false;
        if (
          completed.current ||
          cancelled.current ||
          (!live.current && result.ready && !active && !forceSubscription)
        )
          return;
        return delay;
      },
      deliver: apply,
    });
    return () => {
      live.current = false;
      generation.current += 1;
      checks.dispose();
      startSession.reset();
      authorizeService.reset();
      recovery.current?.abort();
      recovery.current = null;
      recoveryPopup.current?.close();
      recoveryPopup.current = null;
      intentRecovery.close();
      popup.current?.close();
      popup.current = null;
    };
    // The serialized target makes this lifecycle independent of parent renders.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [identity, canCheck, readRuntime, retryFloor, terminalError]);
  const connect = () => {
    if (busy || starting.current || recovery.current !== null || report === undefined) return;
    cancelled.current = false;
    if (
      intentRecovery.needsResume &&
      report.ready &&
      forceDone.current &&
      intentRecovery.pending === undefined
    ) {
      try {
        intentRecovery.confirm();
        setError(undefined);
      } catch {
        setError('Browser recovery could not be saved. Please try again.');
      }
      return;
    }
    openPopup();
    sequence.current = true;
    setRunning(true);
    setError(undefined);
    if (attempt.current !== undefined) navigatePopup(attempt.current.hosted_url);
    else void startNext(report);
  };
  const cancel = () => {
    cancelConnection('cancel');
    onCancel?.();
  };
  const authorize = async () => {
    if (busy || starting.current || report === undefined || recovery.current !== null) return;
    onRecoverySelected();
    const authorizationWindow = window.open('about:blank', '_blank', 'popup,width=580,height=760');
    if (authorizationWindow === null) {
      setError('Allow pop-ups to authorize required services. Your draft is still here.');
      return;
    }
    authorizationWindow.opener = null;
    recoveryPopup.current = authorizationWindow;
    const controller = createRequestCancellation();
    recovery.current = controller;
    setError(undefined);
    try {
      const location = window.location;
      const returnTo = location.pathname + location.search;
      const destination = await authorizeService.mutateAsync(() => {
        controller.signal.throwIfAborted();
        return startServiceAuthorization(target, report.owner, returnTo, controller.signal);
      });
      if (controller.signal.aborted) return;
      // Leave the draft tab open while the separate window requests consent.
      recoveryPopup.current = null;
      cancel();
      if (!authorizationWindow.closed)
        navigateToServiceAuthorization(authorizationWindow, destination);
    } catch {
      if (!controller.signal.aborted) {
        authorizationWindow.close();
        recoveryPopup.current = null;
        setError('Service authorization could not start. Your draft is still here.');
      }
    } finally {
      if (recovery.current === controller) recovery.current = null;
    }
  };
  const sameTabUrl =
    recoveryEnabled &&
    target.type === 'launch' &&
    blocked &&
    !busy &&
    !intentRecovery.needsResume &&
    handoff !== undefined &&
    report?.owner === handoff.owner &&
    report.services.some((row) => row.service === handoff.service_id && row.kind === 'nyxid')
      ? handoff.hosted_url
      : undefined;
  const continueInSameTab = () => {
    if (
      sameTabUrl !== undefined &&
      handoff !== undefined &&
      target.type === 'launch' &&
      rememberSameTabReturn(target.id, handoff.expires_at)
    )
      return true;
    setError('Your return to CMA could not be saved. Allow pop-ups or try again.');
    return false;
  };
  return (
    <ConnectionWizardContent
      {...{
        retryFloor,
        report,
        handoff,
        running,
        busy,
        blocked,
        sameTabUrl,
        continueInSameTab,
        error,
        terminalError,
        done,
        forceSubscription,
        description,
        presentation,
        openWhileChecking,
        onDialogOpen,
        dialogTitle,
        onCancel,
        onRetry,
        connect,
        cancel,
        authorize,
        repositoryRepair: repositoryRecovery ? target : undefined,
        resumeRequired: intentRecovery.needsResume,
      }}
    />
  );
}
