import { useId, useLayoutEffect, useRef, useState, type FormEvent } from 'react';
import { ApiError, type OwnerSandboxQuota } from '@cma/client';
import { useOwnerQuota } from '../data/operator/ownerOperations';
import { invalidateToasts, publishToast, setToastScope } from '../state/toasts';
import { AsyncStatus } from '../ui/AsyncStatus';
import { Button } from '../ui/Button';
import { Form } from '../ui/Form';
import { FormField } from '../ui/forms/FormField';
import { fieldState } from '../ui/forms/fieldBinding';
import { Input } from '../ui/Input';
import { Modal } from '../ui/Modal';
import { Skeleton } from '../ui/Skeleton';
import type { OperatorClient } from '../api/operator';
import { MAX_SANDBOX_LIMIT } from './scalarSettings';
import styles from './OwnerOperations.module.css';

interface QuotaProps {
  readonly client: OperatorClient;
  readonly owner: string;
  readonly ownerLabel?: string;
  readonly viewer: string | null;
  readonly epoch: number;
}

type Mode = 'edit' | 'reset';

export function OwnerQuota({ client, owner, ownerLabel, viewer, epoch }: QuotaProps) {
  const quota = useOwnerQuota(client, owner);
  const { data, error, loading, saving } = quota;
  const [mode, setMode] = useState<Mode>();
  const [problem, setProblem] = useState<string>();
  const title = useId();
  const edit = useRef<HTMLButtonElement>(null);
  const resource = JSON.stringify(['sandbox-quota', owner]);
  useLayoutEffect(() => {
    return () => invalidateToasts({ viewerId: viewer, authEpoch: epoch, resource });
  }, [viewer, epoch, resource]);
  const denied = error instanceof ApiError && [401, 403].includes(error.status);
  const check = async () => {
    const current = await quota.refresh();
    setMode(undefined);
    if (current) setProblem(undefined);
  };
  const saved = (quota: OwnerSandboxQuota) => {
    const scope = {
      viewerId: viewer,
      authEpoch: epoch,
      resource,
      stateRevision: String(quota.revision),
    };
    setToastScope(scope);
    publishToast({
      scope,
      id: resource,
      tone: 'success',
      message:
        quota.override_limit === null ? 'Default Sandbox limit restored.' : 'Sandbox limit saved.',
    });
    setMode(undefined);
  };
  return (
    <section aria-labelledby={title} className={styles.quota}>
      <div className={styles.summary}>
        <h3 id={title}>Sandbox quota</h3>
        {problem && data ? (
          <span>Current limit unconfirmed</span>
        ) : data ? (
          <>
            <strong>{data.effective_limit} effective</strong>
            {data.override_limit === null ? (
              <span>Platform default {data.default_limit}</span>
            ) : (
              <span>
                Custom {data.override_limit} · Default {data.default_limit}
              </span>
            )}
          </>
        ) : loading ? (
          <AsyncStatus live="polite" aria-label="Loading Sandbox limit">
            <Skeleton width={116} />
          </AsyncStatus>
        ) : (
          <AsyncStatus
            as="span"
            kind="error"
            message={denied ? 'Access restricted.' : 'Limit unavailable.'}
          />
        )}
      </div>
      <div className={styles.actions}>
        {problem && !denied ? (
          <Button
            size="sm"
            variant="outline"
            ref={edit}
            disabled={loading}
            onClick={() => void check()}
          >
            Check current limit
          </Button>
        ) : data ? (
          <>
            <Button
              size="sm"
              variant="primary"
              ref={edit}
              disabled={saving || loading}
              onClick={() => setMode('edit')}
            >
              Set sandbox quota
            </Button>
            {data.override_limit !== null && (
              <Button size="sm" disabled={saving || loading} onClick={() => setMode('reset')}>
                Reset default
              </Button>
            )}
          </>
        ) : (
          !loading &&
          !denied && (
            <Button size="sm" variant="outline" onClick={() => void quota.refresh()}>
              Retry quota
            </Button>
          )
        )}
      </div>
      {mode && data && (
        <QuotaDialog
          current={data}
          owner={ownerLabel || 'the selected user'}
          reset={mode === 'reset'}
          quota={quota}
          problem={problem}
          setProblem={setProblem}
          check={check}
          onClose={() => setMode(undefined)}
          onSaved={saved}
          getReturnFocus={() => edit.current}
        />
      )}
    </section>
  );
}

function QuotaDialog({
  current,
  owner,
  reset,
  quota,
  problem,
  setProblem,
  check,
  onClose,
  onSaved,
  getReturnFocus,
}: {
  readonly current: OwnerSandboxQuota;
  readonly owner: string;
  readonly reset: boolean;
  readonly quota: ReturnType<typeof useOwnerQuota>;
  readonly problem?: string;
  readonly setProblem: (message: string) => void;
  readonly check: () => Promise<void>;
  readonly onClose: () => void;
  readonly onSaved: (quota: OwnerSandboxQuota) => void;
  readonly getReturnFocus: () => HTMLElement | null;
}) {
  const formId = useId();
  const [basis] = useState(current);
  const [draft, setDraft] = useState(String(basis.override_limit ?? basis.default_limit));
  const [invalid, setInvalid] = useState(0);
  const [review, setReview] = useState(reset);
  const limit = reset ? null : Number(draft);
  const error =
    !/^\d+$/.test(draft) || Number(draft) > MAX_SANDBOX_LIMIT
      ? 'Enter a whole number from 0 to 65535.'
      : limit !== null && limit === basis.override_limit
        ? 'Enter a different limit.'
        : undefined;
  const busy = quota.loading || quota.saving;
  async function submit(event: FormEvent) {
    event.preventDefault();
    if (busy) return;
    if (problem || current.revision !== basis.revision) {
      await check();
      return;
    }
    if (error) {
      setInvalid((count) => count + 1);
      return;
    }
    if (!review) {
      setReview(true);
      return;
    }
    try {
      const result = await quota.change(basis.revision, limit);
      if (result) onSaved(result);
    } catch (error) {
      const status = error instanceof ApiError ? error.status : undefined;
      setProblem(
        status === 409
          ? 'The limit changed. Check the current value before editing again.'
          : status === 401 || status === 403
            ? 'You no longer have permission to change this limit.'
            : status === 422
              ? 'This change was declined. Check the current limit and try another value.'
              : 'The change could not be confirmed. Check the current limit before trying again.',
      );
    }
  }
  return (
    <Modal
      open
      title={
        reset
          ? 'Restore the default limit?'
          : review
            ? 'Confirm Sandbox limit'
            : 'Edit Sandbox limit'
      }
      onClose={onClose}
      getReturnFocus={getReturnFocus}
      recoverFocusOnContentChange
      dismissible={!busy}
      footer={
        <>
          <Button disabled={busy} onClick={onClose}>
            Cancel
          </Button>
          {review && !reset && !problem && (
            <Button disabled={busy} onClick={() => setReview(false)}>
              Back
            </Button>
          )}
          <Button type="submit" form={formId} variant="primary" disabled={busy}>
            {problem ? 'Check current limit' : review ? 'Confirm change' : 'Review change'}
          </Button>
        </>
      }
    >
      <Form
        id={formId}
        noValidate
        invalidSubmit={invalid}
        onSubmit={(event) => void submit(event)}
        className={styles.form}
      >
        <p>
          Current limit for <strong>{owner}</strong> is {basis.effective_limit}.
        </p>
        {review ? (
          <>
            <p>
              {reset
                ? 'Remove the custom limit and follow the platform default, currently ' +
                  basis.default_limit +
                  '.'
                : 'Set the custom limit to ' + limit + '.'}
            </p>
            <p className={styles.hint}>
              {(limit ?? basis.default_limit) === 0
                ? 'This prevents new Sandboxes. Existing Sandboxes will keep running.'
                : 'Existing Sandboxes will keep running. Platform restrictions still apply.'}
            </p>
          </>
        ) : (
          <FormField
            label="New Sandbox limit"
            hint="0 blocks new Sandboxes. The maximum is 65535."
            revision={draft}
            state={fieldState(draft, invalid ? error : undefined)}
            className={styles.field}
            hintClassName={styles.hint}
            errorClassName={styles.error}
          >
            {(binding) => (
              <Input
                {...binding}
                value={draft}
                inputMode="numeric"
                onChange={(event) => setDraft(event.target.value)}
              />
            )}
          </FormField>
        )}
        {problem && <AsyncStatus className={styles.error} kind="error" message={problem} />}
      </Form>
    </Modal>
  );
}
