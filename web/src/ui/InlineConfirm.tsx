import { useId, type MouseEventHandler } from 'react';
import { Button } from './Button';
import './InlineConfirm.css';

/**
 * A destructive question asked in place of the controls that raised it — §7.
 *
 * Exported beside the dialog because it is the answer to "how do I confirm
 * something while a dialog is open": never a second dialog over the first.
 */
interface ConfirmProps {
  readonly question: string;
  readonly confirmLabel: string;
  readonly onConfirm: MouseEventHandler<HTMLButtonElement>;
  readonly onCancel: () => void;
  readonly busy?: boolean;
  readonly cancelDisabled?: boolean;
  readonly autoFocusCancel?: boolean;
}

export function InlineConfirm({
  question,
  confirmLabel,
  onConfirm,
  onCancel,
  busy = false,
  cancelDisabled = false,
  autoFocusCancel = false,
}: ConfirmProps) {
  const questionId = useId();

  return (
    <div className="confirm" role="group">
      <span id={questionId} className="confirm__question">
        {question}
      </span>
      <Button
        variant="outline"
        size="sm"
        aria-describedby={questionId}
        disabled={cancelDisabled}
        autoFocus={autoFocusCancel}
        onClick={onCancel}
      >
        Keep it
      </Button>
      <Button
        size="sm"
        variant="primary"
        aria-describedby={questionId}
        disabled={busy}
        onClick={onConfirm}
      >
        {confirmLabel}
      </Button>
    </div>
  );
}
