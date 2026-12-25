import { use, useCallback, useLayoutEffect, useRef, useState } from 'react';
import { connectionCopy } from '../vocabulary/connect';
import { ConnectionWizard } from './ConnectionWizard';
import { OtherAccount } from './otherAccount';
import { isConnectionReport, type ConnectionReport, type ConnectionTarget } from './client';
import { readConnectionReadiness } from '../data/connections/readiness';
import { readWithConnectionCooldown } from '../data/connections/readCooldown';
import { isTransientReadCancellation, useTransientRead } from '../data/transientRead';

const ACTION_CHECK_TIMEOUT_MS = 15_000;

interface PendingAction {
  readonly id: number;
  readonly target: ConnectionTarget;
  readonly action: (report: ConnectionReport) => void;
  readonly forceSubscription: boolean;
  readonly openWhileChecking?: boolean;
  readonly owner?: string;
  readonly cancelRead?: () => void;
  readonly onCancelled?: () => void;
}

/** Keep the original operation in memory; only the verified server result releases it. */
export function useConnectionGate(
  enabled = true,
  scope?: object,
  description?: string,
  repositoryRecovery = false,
) {
  const otherAccount = use(OtherAccount);
  const readConnection = useTransientRead();
  const [actionView, setActionView] = useState<{
    readonly action: PendingAction;
    readonly phase: 'checking' | 'interactive';
  }>();
  const [error, setError] = useState<string>();
  const active = useRef<PendingAction | undefined>(undefined);
  const serial = useRef(0);
  const cancel = useCallback(() => {
    active.current?.cancelRead?.();
    active.current?.onCancelled?.();
    active.current = undefined;
    setActionView(undefined);
  }, []);
  useLayoutEffect(() => cancel, [cancel, enabled, scope]);
  const run = (
    target: ConnectionTarget,
    action: (report: ConnectionReport) => void,
    forceSubscription = false,
    owner?: string,
  ) => {
    if (!enabled || active.current !== undefined) return;
    const value = {
      id: ++serial.current,
      target,
      action,
      forceSubscription,
      owner,
      openWhileChecking: true,
    };
    active.current = value;
    setError(undefined);
    setActionView({ action: value, phase: 'interactive' });
  };
  const complete = (value: PendingAction, report: ConnectionReport) => {
    if (active.current !== value) return;
    active.current = undefined;
    setActionView(undefined);
    value.action(report);
  };
  const checkAndRun = async (
    target: ConnectionTarget,
    owner: string,
    action: (report: ConnectionReport) => void,
    prepared?: () => ConnectionReport | undefined,
    onCancelled?: () => void,
    /** Ends the read after 15 seconds. After a failure the next one for `cooldown` has to wait. */
    limited?: { readonly cooldown?: object },
  ) => {
    if (!enabled || active.current !== undefined) {
      onCancelled?.();
      return;
    }
    let cancelRead: (() => void) | undefined;
    const value: PendingAction = {
      id: ++serial.current,
      target,
      action,
      owner,
      forceSubscription: false,
      cancelRead: () => cancelRead?.(),
      onCancelled,
    };
    active.current = value;
    setError(undefined);
    setActionView({ action: value, phase: 'checking' });
    try {
      let report = prepared?.();
      if (!report) {
        const request = readConnection(owner, (signal) => {
          if (limited === undefined) return readConnectionReadiness(target, signal);
          const bounded = AbortSignal.any([signal, AbortSignal.timeout(ACTION_CHECK_TIMEOUT_MS)]);
          return readWithConnectionCooldown(limited.cooldown, owner, bounded, () =>
            readConnectionReadiness(target, bounded),
          );
        });
        cancelRead = request.cancel;
        report = await request.result;
      }
      if (active.current !== value) return;
      if (limited !== undefined && !isConnectionReport(report))
        throw new Error('The connections could not be verified. Please try sending again.');
      if (!report.owner)
        throw new Error('The connections could not be verified. Please try sending again.');
      if (report.owner !== owner) {
        if (!otherAccount)
          throw new Error('Your CMA account changed. Open the Agent again to continue.');
        cancel();
        otherAccount();
        return;
      }
      if (report.ready) complete(value, report);
      else if (report.services.some((row) => row.state === 'missing' || row.state === 'inactive'))
        setActionView({ action: value, phase: 'interactive' });
      else throw new Error('The connections could not be verified. Please try sending again.');
    } catch (cause) {
      if (active.current !== value) return;
      cancel();
      setError(
        isTransientReadCancellation(cause)
          ? 'The connections could not be verified. Please try sending again.'
          : cause instanceof DOMException && cause.name === 'TimeoutError'
            ? 'The connection check timed out. Please try sending again.'
            : cause instanceof Error
              ? cause.message
              : 'The connections could not be verified. Please try sending again.',
      );
    }
  };
  const current = actionView?.action;
  const dialog =
    !enabled || !current || actionView.phase !== 'interactive' ? null : (
      <ConnectionWizard
        key={current.id}
        target={current.target}
        presentation="dialog"
        openWhileChecking={current.openWhileChecking}
        dialogTitle="Connect your accounts"
        forceSubscription={current.forceSubscription}
        expectedOwner={current.owner}
        description={
          description ??
          (current.forceSubscription ? undefined : connectionCopy.continueAutomatically)
        }
        repositoryRecovery={repositoryRecovery}
        onReady={(report) => complete(current, report)}
        onCancel={cancel}
      />
    );
  return {
    run,
    checkAndRun,
    cancel,
    cancelFor: (target: ConnectionTarget) => {
      if (active.current?.target === target) cancel();
    },
    dialog,
    pending: enabled && actionView !== undefined,
    error,
    clearError: () => setError(undefined),
  };
}
