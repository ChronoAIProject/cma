import { useId, useLayoutEffect, useRef, useState } from 'react';
import { useForm } from 'react-hook-form';
import { connectionCopy, describeConnectionChoice } from '../vocabulary/connect';
import { Alert } from '../ui/Alert';
import { AsyncStatus } from '../ui/AsyncStatus';
import { Button } from '../ui/Button';
import { Card } from '../ui/Card';
import { Form } from '../ui/Form';
import { IconCopyOutline16 } from '../ui/icons';
import { ListRow } from '../ui/ListRow';
import { Modal } from '../ui/Modal';
import { StateDot } from '../ui/StateDot';
import {
  subscriptionService,
  type ConnectionReport,
  type ConnectionRow,
  type ConnectionTarget,
  type StartedConnection,
} from './client';
import { needsManualGitHubRepair } from './RepositoryConnectionRepair';
import { GitHubConnectionCard } from './GithubConnectionCard';
import { ConnectionRetryNotice } from './ConnectionRetryNotice';
import type { useConnectionRetry } from './connectionRetry';
import styles from './ConnectionWizard.module.css';

type ConnectionAction = 'connect' | 'authorize';

interface ViewProps {
  retryFloor: ReturnType<typeof useConnectionRetry>;
  report: ConnectionReport | undefined;
  handoff: StartedConnection | undefined;
  running: boolean;
  busy: boolean;
  blocked: boolean;
  sameTabUrl: string | undefined;
  continueInSameTab: () => boolean;
  error: string | undefined;
  terminalError: boolean;
  done: boolean;
  forceSubscription: boolean;
  description: string;
  presentation: 'inline' | 'dialog';
  dialogTitle: string;
  openWhileChecking?: boolean;
  onDialogOpen?: () => void;
  onCancel: (() => void) | undefined;
  onRetry: () => void;
  connect: () => void;
  cancel: () => void;
  authorize: () => Promise<void>;
  resumeRequired: boolean;
  repositoryRepair?: ConnectionTarget;
}

// The subscription row follows the ChatGPT sign-in the user sees.
function connectionName(row: { readonly service: string; readonly display_name: string }) {
  return row.service === subscriptionService ? 'Your ChatGPT subscription' : row.display_name;
}

function rowStatusText(
  row: ConnectionRow,
  handoffServiceId: string | undefined,
  repositoryRepair: boolean,
) {
  if (row.state === 'satisfied') return 'Connected';
  if (row.service === handoffServiceId) return 'Waiting for sign-in';
  if (repositoryRepair && row.service === 'api-github') {
    return row.state === 'inactive' ? 'Inactive in NyxID' : 'Check GitHub access';
  }
  return 'Connection needed';
}

function rowDotState(row: ConnectionRow, handoffServiceId: string | undefined) {
  if (row.state === 'satisfied') return 'done' as const;
  if (row.service === handoffServiceId) return 'ongoing' as const;
  return 'warning' as const;
}

export function ConnectionWizardView({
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
  description: verificationDescription,
  presentation,
  dialogTitle,
  openWhileChecking,
  onDialogOpen,
  onCancel,
  onRetry,
  connect,
  cancel,
  authorize,
  resumeRequired,
  repositoryRepair: repositoryTarget,
}: ViewProps) {
  const formId = useId();
  const [scroll, setScroll] = useState<HTMLElement | null>(null);
  const [overflows, setOverflows] = useState(false);
  const [copiedCode, setCopiedCode] = useState<string>();
  const waiting = retryFloor.remaining() > 0;
  const open =
    presentation === 'dialog' &&
    !done &&
    (openWhileChecking ||
      resumeRequired ||
      ((waiting || error !== undefined) && onDialogOpen === undefined) ||
      (report !== undefined && (!report.ready || forceSubscription || handoff !== undefined)));
  useLayoutEffect(() => {
    if (open) onDialogOpen?.();
  }, [open, onDialogOpen]);
  useLayoutEffect(() => {
    const content = scroll?.firstElementChild;
    if (!scroll || !content) return;
    const measure = () => setOverflows(scroll.scrollHeight > scroll.clientHeight);
    measure();
    const observer = new ResizeObserver(measure);
    observer.observe(scroll);
    observer.observe(content);
    return () => observer.disconnect();
  }, [scroll]);
  const connected = report?.services.filter((row) => row.state === 'satisfied').length ?? 0;
  const missing = report?.services.filter((row) => row.state !== 'satisfied') ?? [];
  const repositoryRepair = Boolean(repositoryTarget && report && needsManualGitHubRepair(report));
  const canConnect = !busy && !done && !terminalError && report !== undefined && !repositoryRepair;
  const offersAuthorization =
    !repositoryRepair &&
    !terminalError &&
    report?.service_authorization_recovery === true &&
    !running &&
    onCancel !== undefined &&
    missing.some((row) => row.kind === 'nyxid');
  const connectLabel = busy
    ? 'Preparing sign-in…'
    : resumeRequired && report?.ready && !forceSubscription
      ? 'Continue'
      : handoff !== undefined
        ? 'Open sign-in window'
        : forceSubscription
          ? 'Sign in to your ChatGPT subscription again'
          : missing.length === 1 && missing[0]?.service === subscriptionService
            ? 'Sign in to your ChatGPT subscription'
            : 'Connect all';
  const description =
    resumeRequired && verificationDescription !== connectionCopy.retryAfterAuthorization
      ? undefined
      : offersAuthorization && !done
        ? describeConnectionChoice(verificationDescription, connectLabel)
        : verificationDescription;
  const submitting = useRef(false);
  const form = useForm<{ action: ConnectionAction }>({
    defaultValues: { action: 'connect' },
  });
  const submit = (action: ConnectionAction) => {
    if (submitting.current) return;
    form.setValue('action', action);
    const selected = form.getValues('action');
    if (selected === 'authorize' ? !offersAuthorization || busy : !canConnect) {
      form.setError('action', { message: 'Verify your connections and try again.' });
      return;
    }
    form.clearErrors('action');
    submitting.current = true;
    // Keep the popup opening inside the originating keyboard or click event.
    void (async () => {
      if (selected === 'authorize') await authorize();
      else connect();
    })()
      .catch(() => {
        form.setError('action', { message: 'Sign-in could not start. Please try again.' });
      })
      .finally(() => {
        submitting.current = false;
      });
  };
  const actionError = error ?? form.formState.errors.action?.message;
  const checking = report === undefined && actionError === undefined && !waiting && !terminalError;
  const unavailableBeforeReport =
    report === undefined && !terminalError && (actionError !== undefined || waiting);
  const copyCode = async (code: string) => {
    try {
      await navigator.clipboard?.writeText(code);
      setCopiedCode(code);
    } catch {
      /* Clipboard access is optional; the code stays selectable on screen. */
    }
  };

  const renderActions = () => {
    if (done) {
      if (!running && onCancel === undefined) return null;
      return (
        <Button variant="outline" onClick={cancel}>
          Cancel
        </Button>
      );
    }
    if (terminalError) {
      if (onCancel === undefined && presentation === 'inline') return null;
      return (
        <Button variant="outline" onClick={cancel}>
          Close
        </Button>
      );
    }
    if (repositoryRepair) {
      return (
        <>
          {running || onCancel !== undefined ? (
            <Button variant="ghost" onClick={cancel}>
              Cancel
            </Button>
          ) : null}
          <Button variant="primary" onClick={onRetry}>
            Verify again
          </Button>
        </>
      );
    }
    if (unavailableBeforeReport) {
      return (
        <>
          {running || onCancel !== undefined ? (
            <Button variant="ghost" onClick={cancel}>
              Cancel
            </Button>
          ) : null}
          <Button variant="primary" onClick={onRetry}>
            Verify again
          </Button>
        </>
      );
    }
    return (
      <>
        {sameTabUrl === undefined ? null : (
          <a
            className={styles.sameTabLink}
            href={sameTabUrl}
            onClick={(event) => {
              if (!continueInSameTab()) event.preventDefault();
            }}
          >
            {connectionCopy.sameTab}
          </a>
        )}
        {offersAuthorization ? (
          <Button
            variant="outline"
            placement={styles.authorizationPlacement}
            onClick={() => submit('authorize')}
            disabled={busy}
          >
            Authorize required services
          </Button>
        ) : null}
        {running || onCancel !== undefined ? (
          <Button variant="ghost" onClick={cancel}>
            Cancel
          </Button>
        ) : null}
        {error !== undefined || waiting ? (
          <Button variant="outline" onClick={onRetry}>
            Verify again
          </Button>
        ) : null}
        <Button
          variant="primary"
          type={presentation === 'dialog' ? 'submit' : 'button'}
          form={presentation === 'dialog' ? formId : undefined}
          onClick={presentation === 'inline' ? () => submit('connect') : undefined}
          disabled={!canConnect}
        >
          {connectLabel}
        </Button>
      </>
    );
  };

  const actions = renderActions();

  const body = (
    <div className={styles.wizard}>
      {presentation === 'inline' && description ? (
        <p className={styles.description}>{description}</p>
      ) : null}
      {waiting ? (
        <ConnectionRetryNotice key={retryFloor.notBefore} retryFloor={retryFloor} />
      ) : null}
      {checking ? (
        <div className={styles.checking}>
          <StateDot size={10} state="ongoing" />
          <AsyncStatus as="p" live="polite">
            Checking your connections…
          </AsyncStatus>
        </div>
      ) : null}
      {report !== undefined ? (
        <div className={styles.summary}>
          <AsyncStatus as="p" live="polite" className={styles.count}>
            {connected} of {report.services.length} connections verified
          </AsyncStatus>
          {report.services.length > 0 ? (
            <div
              className={styles.progress}
              role="progressbar"
              aria-label="Connection verification progress"
              aria-valuemin={0}
              aria-valuemax={report.services.length}
              aria-valuenow={connected}
            >
              {report.services.map((row, index) => {
                const verified = index < connected;
                return (
                  <span
                    key={row.service}
                    className={
                      verified
                        ? `${styles.progressSegment} ${styles.progressSegmentDone}`
                        : styles.progressSegment
                    }
                    data-verified={verified ? 'true' : 'false'}
                  />
                );
              })}
            </div>
          ) : null}
        </div>
      ) : null}
      {!repositoryRepair && handoff !== undefined ? (
        <Card layout="body">
          <div className={styles.handoff}>
            {handoff.user_code === undefined ? null : (
              <>
                <div className={styles.handoffHeader}>
                  <p className={styles.handoffTitle}>
                    Sign in to your ChatGPT subscription using this one-time code:
                  </p>
                  <p className={styles.handoffCopy}>
                    Enter it on the OpenAI page. Your subscription stays connected to your CMA
                    account.
                  </p>
                </div>
                <div className={styles.codePlate}>
                  <strong className={styles.code}>{handoff.user_code}</strong>
                  <Button
                    size="sm"
                    variant="outline"
                    icon={<IconCopyOutline16 size={14} />}
                    onClick={() => void copyCode(handoff.user_code!)}
                  >
                    {copiedCode === handoff.user_code ? 'Copied' : 'Copy'}
                  </Button>
                </div>
              </>
            )}
            <div className={styles.handoffStatus}>
              <StateDot size={10} state="ongoing" />
              <AsyncStatus as="p" live="polite">
                {sameTabUrl !== undefined
                  ? connectionCopy.blocked
                  : blocked
                    ? 'Open the sign-in window to continue. CMA will keep checking here.'
                    : 'Finish sign-in in the other window. CMA is checking automatically…'}
              </AsyncStatus>
            </div>
          </div>
        </Card>
      ) : null}
      {report !== undefined
        ? (['nyxid', 'codex'] as const).map((kind) => {
            const rows = report.services.filter((row) => row.kind === kind);
            return (
              <div className={styles.group} key={kind}>
                <h3 className={styles.groupTitle}>
                  {kind === 'nyxid' ? 'NyxID services' : 'Model subscription'}
                </h3>
                <Card layout="list">
                  {rows.length > 0 ? (
                    rows.map((row) => {
                      const dotState = rowDotState(row, handoff?.service_id);
                      const statusTone = dotState === 'warning' ? 'warning' : 'neutral';
                      return (
                        <ListRow
                          key={row.service}
                          layout="adaptive"
                          leading={<StateDot size={10} state={dotState} />}
                          title={connectionName(row)}
                          trailing={
                            <span className={styles.statusChip} data-tone={statusTone}>
                              {rowStatusText(row, handoff?.service_id, repositoryRepair)}
                            </span>
                          }
                        />
                      );
                    })
                  ) : (
                    <p className={styles.emptyGroup}>
                      {kind === 'nyxid'
                        ? 'No additional services required.'
                        : 'No separate model subscription required.'}
                    </p>
                  )}
                </Card>
              </div>
            );
          })
        : null}
      {repositoryRepair && report && repositoryTarget ? (
        <GitHubConnectionCard owner={report.owner} target={repositoryTarget} repositoryRecovery />
      ) : null}
      {resumeRequired ? (
        <Alert tone="info">
          Sign-in was interrupted. Your original action is waiting for your confirmation.
        </Alert>
      ) : null}
      {done ? <Alert tone="success">All connections verified.</Alert> : null}
      {terminalError ? (
        <Alert tone="error" title="This Sandbox is no longer available">
          This Sandbox or connection request could not be found. It may have been removed or
          expired. Close this dialog and open an active Sandbox to continue.
        </Alert>
      ) : actionError !== undefined ? (
        report === undefined ? (
          <Alert tone="error" title="Could not verify your connections">
            {actionError}
          </Alert>
        ) : (
          <Alert tone="error">{actionError}</Alert>
        )
      ) : null}
      {presentation === 'inline' && actions !== null ? (
        <div className={styles.inlineActions}>{actions}</div>
      ) : null}
    </div>
  );

  const connections = (
    <section
      ref={presentation === 'dialog' ? setScroll : undefined}
      className={presentation === 'dialog' ? styles.scroll : undefined}
      data-connection-error={actionError !== undefined || terminalError ? '' : undefined}
      tabIndex={presentation === 'dialog' ? (overflows ? 0 : -1) : undefined}
      aria-label="Required connections"
      aria-busy={busy || checking}
    >
      {body}
    </section>
  );
  if (presentation === 'inline') return connections;
  // Check connected accounts without moving focus. Open recovery only when
  // the server reports work to do, or verification needs a retry.
  return (
    <Modal
      open={open}
      title={dialogTitle}
      description={description}
      footer={actions ?? undefined}
      onClose={cancel}
      placement={styles.dialogPlacement}
      bodyPlacement={styles.bodyPlacement}
    >
      <Form
        id={formId}
        className={styles.form}
        onSubmit={(event) => {
          event.preventDefault();
          event.stopPropagation();
          submit('connect');
        }}
      >
        {connections}
      </Form>
    </Modal>
  );
}
