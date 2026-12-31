import { useOperatorReadActions } from '../data/operator/reads';
import { useLayoutEffect, useRef, useState } from 'react';
import type { AutoPausePreview, PauseIdleNow } from '@cma/client';
import { Button } from '../ui/Button';
import { focusLostToDocument } from '../ui/focus';
import { describeAutoPauseRefusal } from './autoPauseRefusals';
import type { OperatorClient } from '../api/operator';
import { operatorFailure, type OperatorFailure } from '../data/operator/failure';
import { FailureNotice } from './records';

function previewAnnouncement(preview: AutoPausePreview): string {
  if (preview.enabled === false) {
    return 'Idle Sandbox preview updated: automatic pause is disabled.';
  }
  const refusalCount = preview.refusals?.length ?? 0;
  const sandboxWord = preview.candidates === 1 ? 'Sandbox' : 'Sandboxes';
  const refusalPart =
    refusalCount > 0 ? `, ${refusalCount} ${refusalCount === 1 ? 'refusal' : 'refusals'}` : '';
  const unconfirmedPart = (preview.failed ?? 0) > 0 ? ' Unconfirmed checks remain.' : '';
  return `Preview updated: ${preview.candidates} eligible ${sandboxWord}${refusalPart} in this preview batch.${unconfirmedPart}`;
}

function pauseAnnouncement(paused: PauseIdleNow): string {
  if (paused.enabled === false) {
    return 'Idle Sandbox pause updated: automatic pause is disabled.';
  }
  const unconfirmedPart =
    (paused.failed ?? 0) > 0 ? ' Review unconfirmed results before continuing.' : '';
  return `Pause batch updated: ${paused.scheduled} scheduled, ${paused.already_satisfied} already scheduled, ${paused.skipped} skipped.${unconfirmedPart}`;
}

export function AutoPauseControls({
  client,
  disabled,
}: {
  readonly client: OperatorClient;
  readonly disabled: boolean;
}) {
  const reads = useOperatorReadActions(client);
  const [preview, setPreview] = useState<AutoPausePreview>();
  const [paused, setPaused] = useState<PauseIdleNow>();
  const [failure, setFailure] = useState<OperatorFailure>();
  const [busy, setBusy] = useState(false);
  const [liveStatus, setLiveStatus] = useState('');
  const [confirm, setConfirm] = useState<{ cursor?: string }>();
  const pending = useRef(false);
  const previewButtonRef = useRef<HTMLButtonElement>(null);
  const nextPreviewButtonRef = useRef<HTMLButtonElement>(null);
  const pauseButtonRef = useRef<HTMLButtonElement>(null);
  const confirmButtonRef = useRef<HTMLButtonElement>(null);
  const restoreFocusTarget = useRef<'preview' | 'nextPreview' | 'pause' | null>(null);
  const run = async (
    pause: boolean,
    cursor?: string,
    trigger: 'preview' | 'nextPreview' | 'pause' = pause ? 'pause' : 'preview',
  ) => {
    if (pending.current) return;
    const triggerRef =
      trigger === 'preview'
        ? previewButtonRef
        : trigger === 'nextPreview'
          ? nextPreviewButtonRef
          : confirmButtonRef;
    if (document.activeElement === triggerRef.current) {
      restoreFocusTarget.current = trigger;
    }
    pending.current = true;
    setBusy(true);
    setLiveStatus('Checking this batch…');
    setFailure(undefined);
    try {
      if (pause) {
        const result = await client.admin.pauseIdleNow(true, { limit: 25, cursor });
        setPaused(result);
        setConfirm(undefined);
        setLiveStatus(pauseAnnouncement(result));
      } else {
        const result = await reads.idlePreview(cursor);
        setPreview(result);
        setLiveStatus(previewAnnouncement(result));
      }
    } catch (error) {
      setFailure(operatorFailure(error));
      setLiveStatus('');
    } finally {
      pending.current = false;
      setBusy(false);
    }
  };
  useLayoutEffect(() => {
    if (disabled || busy || restoreFocusTarget.current === null) return;
    const target = restoreFocusTarget.current;
    restoreFocusTarget.current = null;
    if (!focusLostToDocument()) return;
    if (target === 'preview') {
      previewButtonRef.current?.focus({ preventScroll: true });
    } else if (target === 'nextPreview') {
      (nextPreviewButtonRef.current ?? previewButtonRef.current)?.focus({ preventScroll: true });
    } else {
      (confirmButtonRef.current ?? pauseButtonRef.current)?.focus({ preventScroll: true });
    }
  }, [busy, disabled]);
  return (
    <div>
      <p>Use saved settings to check up to 25 Sandboxes per batch.</p>
      <div className="operator-actions">
        <Button
          variant="outline"
          size="sm"
          ref={previewButtonRef}
          disabled={disabled || busy}
          onClick={() => void run(false, undefined, 'preview')}
        >
          Preview idle Sandboxes
        </Button>
        {preview?.next == null ? null : (
          <Button
            variant="outline"
            size="sm"
            ref={nextPreviewButtonRef}
            disabled={disabled || busy}
            onClick={() => void run(false, preview.next ?? undefined, 'nextPreview')}
          >
            {(preview.failed ?? 0) > 0 ? 'Retry preview batch' : 'Preview next batch'}
          </Button>
        )}
        <Button
          variant="outline"
          size="sm"
          ref={pauseButtonRef}
          disabled={disabled || busy}
          onClick={() => setConfirm({})}
        >
          Pause idle now
        </Button>
        {paused?.next == null ? null : (
          <Button
            variant="outline"
            size="sm"
            disabled={disabled || busy}
            onClick={() => setConfirm({ cursor: paused.next ?? undefined })}
          >
            {(paused.failed ?? 0) > 0 ? 'Review unconfirmed batch' : 'Pause next batch'}
          </Button>
        )}
      </div>
      {confirm === undefined ? null : (
        <div className="operator-confirm">
          <p>
            Pause eligible Sandboxes in this batch? This bypasses enablement grace only. Active
            work, the idle threshold, and Always on exceptions are rechecked.
          </p>
          <div className="operator-actions">
            <Button
              variant="primary"
              size="sm"
              ref={confirmButtonRef}
              disabled={disabled || busy}
              onClick={() => void run(true, confirm.cursor, 'pause')}
            >
              Confirm pause batch
            </Button>
            <Button
              variant="outline"
              size="sm"
              disabled={busy}
              onClick={() => setConfirm(undefined)}
            >
              Cancel
            </Button>
          </div>
        </div>
      )}
      <p
        className={busy ? undefined : 'sr-only'}
        role="status"
        aria-live="polite"
        aria-atomic="true"
      >
        {liveStatus}
      </p>
      {preview === undefined ? null : (
        <p>
          {preview.enabled === false
            ? 'Auto pause is disabled in saved settings.'
            : `${preview.candidates} eligible Sandboxes in this preview batch.${(preview.failed ?? 0) > 0 ? ' Some checks could not be confirmed.' : ''}`}
        </p>
      )}
      {preview?.refusals?.length ? (
        <ul aria-label="Sandbox preview refusals">
          {preview.refusals.map(({ sandbox_id, reason }) => (
            <li key={sandbox_id}>
              <code>{sandbox_id}</code> · {describeAutoPauseRefusal(reason)}
            </li>
          ))}
        </ul>
      ) : null}
      {paused === undefined ? null : (
        <p>
          {paused.enabled === false
            ? 'Auto pause is disabled; no pauses were scheduled.'
            : `${paused.scheduled} scheduled, ${paused.already_satisfied} already scheduled, ${paused.skipped} skipped in this batch.${(paused.failed ?? 0) > 0 ? ' Some outcomes could not be confirmed. Review before continuing.' : ''}`}
        </p>
      )}
      <FailureNotice failure={failure} />
    </div>
  );
}
