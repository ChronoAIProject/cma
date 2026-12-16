import { Presence } from './Presence';
import { useState, type ReactNode } from 'react';
import { usePress } from 'react-aria/usePress';
import { AsyncStatus } from './AsyncStatus';
import { Button } from './Button';
import { Modal } from './Modal';
import { IconWarningOutline16 } from './icons';
import './RiskConfirmation.css';
import styles from './RiskConfirmation.module.css';

/**
 * Confirming something that cannot be undone — the shared style contracts
 *
 * The safeguard is the tick, not the colour. A red button is a colour a
 * person can click as fast as any other; a checkbox is a second, deliberate
 * act, and the confirm key is unavailable until it happens.
 *
 * Used where the consequence is loss, plus §12.4's one bounded exception for
 * an ambiguous initial task that may execute twice. An ordinary action that
 * can be repeated or reversed asks in place of the row's own controls instead,
 * which is quieter and enough.
 *
 * The acknowledgement is held here rather than by the caller. Every caller
 * would otherwise reset it themselves on close, and one of them would forget
 * — leaving a dialog that opens already ticked, which is the one state this
 * control exists to prevent.
 */

interface RiskConfirmationProps {
  readonly open: boolean;
  readonly title: string;
  /** What will happen, in a sentence. */
  readonly description: ReactNode;
  /** The sentence beside the tick, in the first person. */
  readonly acknowledgeLabel: string;
  readonly confirmLabel: string;
  readonly cancelLabel?: string;
  readonly actionEmphasis?: 'confirm' | 'cancel';
  readonly onCancel: () => void;
  readonly onConfirm: () => void;
  /** Something is already in flight; the confirm key waits for it. */
  readonly busy?: boolean;
  /** Current authority or revisions can prevent confirmation while keeping Cancel available. */
  readonly confirmDisabled?: boolean;
  /** Keep an acknowledged confirmation focused if its target becomes unavailable. */
  readonly preserveConfirmFocus?: boolean;
  /** An unresolved write cannot be dismissed until its same-key result is known. */
  readonly dismissible?: boolean;
  /** A command failure announced without replacing the consequence. */
  readonly failure?: string;
  /** Current command state, announced politely and held in the dialog. */
  readonly status?: string;
  readonly reserveStatusSpace?: boolean;
  readonly getReturnFocus?: () => HTMLElement | null;
}

export function RiskConfirmation({
  open,
  title,
  description,
  acknowledgeLabel,
  confirmLabel,
  cancelLabel = 'Cancel',
  actionEmphasis = 'confirm',
  onCancel,
  onConfirm,
  busy = false,
  confirmDisabled = false,
  preserveConfirmFocus = false,
  dismissible = true,
  failure,
  status,
  reserveStatusSpace = false,
  getReturnFocus,
}: RiskConfirmationProps) {
  const [acknowledged, setAcknowledged] = useState(false);
  const unavailable = busy || confirmDisabled || !acknowledged;
  const focusableRefusal = preserveConfirmFocus && acknowledged && confirmDisabled && !busy;
  const { pressProps } = usePress({
    isDisabled: unavailable,
    shouldCancelOnPointerExit: true,
    onPress: () => {
      setAcknowledged(false);
      onConfirm();
    },
  });

  const close = () => {
    if (!dismissible) return;
    setAcknowledged(false);
    onCancel();
  };

  const statusRegion = (
    <AsyncStatus
      as="p"
      live="polite"
      className={reserveStatusSpace ? `risk__status ${styles.reservedStatus}` : 'risk__status'}
    >
      {status}
    </AsyncStatus>
  );

  return (
    <Modal
      open={open}
      title={title}
      placement={actionEmphasis === 'cancel' ? 'risk risk--retain' : 'risk'}
      dismissible={dismissible}
      getReturnFocus={getReturnFocus}
      onClose={close}
      footer={
        <div
          className={
            actionEmphasis === 'cancel' ? `risk__actions ${styles.retainActions}` : 'risk__actions'
          }
        >
          <Button
            variant={actionEmphasis === 'cancel' ? 'primary' : 'outline'}
            placement="risk__cancel"
            disabled={busy || !dismissible}
            onClick={close}
          >
            {cancelLabel}
          </Button>
          <Button
            {...pressProps}
            variant={actionEmphasis === 'cancel' ? 'outline' : 'primary'}
            placement="risk__confirm"
            disabled={unavailable && !focusableRefusal}
            aria-disabled={focusableRefusal || undefined}
            tabIndex={focusableRefusal ? -1 : undefined}
            onKeyDownCapture={(event) => {
              if ((event.key === ' ' || event.key === 'Enter') && (unavailable || event.repeat)) {
                event.preventDefault();
                event.stopPropagation();
              }
            }}
          >
            {confirmLabel}
          </Button>
        </div>
      }
    >
      <div className="risk__warning" role="alert">
        <IconWarningOutline16 className="risk__icon" />
        <p>{description}</p>
      </div>
      <label className="risk__acknowledgement">
        <input
          type="checkbox"
          checked={acknowledged}
          disabled={busy}
          onChange={(event) => {
            setAcknowledged(event.target.checked);
          }}
        />
        {acknowledgeLabel}
      </label>
      {reserveStatusSpace ? (
        statusRegion
      ) : (
        <Presence>{status === undefined ? null : statusRegion}</Presence>
      )}
      <Presence>
        {failure === undefined ? null : (
          <p className="risk__failure" role="alert">
            {failure}
          </p>
        )}
      </Presence>
    </Modal>
  );
}
