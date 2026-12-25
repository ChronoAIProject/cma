import { useId } from 'react';
import { createPortal } from 'react-dom';
import { Button } from '../ui/Button';
import { IconStopFill16 } from '../ui/icons';
import { stopView, type StopState } from './live';
import { RESPONSE_STOP_COMMAND_NOTICE } from './stopAgentCopy';

/** What the composer shows for Stop. Everything comes from the one Stop state. */
export function responseStop({
  stop,
  running,
  busy,
  locked,
  shownAtReply,
}: {
  readonly stop: StopState;
  readonly running: boolean;
  /** Another action of this Agent is on its way. */
  readonly busy: boolean;
  /** Access is checked again, so nothing can be pressed for a moment. */
  readonly locked: boolean;
  /** The reply already shows the text, so here it only describes the button. */
  readonly shownAtReply: boolean;
}) {
  const view = stopView(stop, running);
  const offered = running && view.enabled && !busy;
  const repeated = shownAtReply && view.atReply;
  const text = (repeated ? view.buttonText : undefined) ?? view.text;
  return {
    enabled: offered && !locked,
    inProgress: view.inProgress,
    repeated,
    notice:
      repeated && offered
        ? undefined
        : (text ?? (busy ? 'Another Agent action is pending.' : undefined)),
    checkStatus: !repeated && !locked && view.next?.action === 'reload' ? view.next : undefined,
  };
}

export function ResponseStop({
  control,
  shortcut,
  statusSlot,
  onStop,
  onReload,
}: {
  control: ReturnType<typeof responseStop>;
  shortcut: boolean;
  statusSlot?: HTMLDivElement | null;
  onStop: () => void;
  onReload?: () => void;
}) {
  const id = useId();
  const scopeId = `${id}-scope`;
  const hint = control.notice ?? (shortcut ? 'Esc to stop' : undefined);
  const visible = control.notice !== undefined && !control.repeated;
  const description = [hint && id, control.enabled && scopeId].filter(Boolean).join(' ');
  const action = shortcut ? 'Stop response (Esc)' : 'Stop response';
  const feedback = (
    <>
      {hint ? (
        <span
          id={id}
          className={visible ? 'agent-composer__stop-hint' : 'sr-only'}
          role={visible ? 'status' : undefined}
        >
          {hint}
        </span>
      ) : null}
      {control.checkStatus && onReload ? (
        <Button size="sm" disabled={control.checkStatus.working} onClick={onReload}>
          {control.checkStatus.working ? 'Checking…' : control.checkStatus.label}
        </Button>
      ) : null}
    </>
  );
  return (
    <>
      {control.enabled ? (
        <span className="sr-only" id={scopeId}>
          {RESPONSE_STOP_COMMAND_NOTICE}
        </span>
      ) : null}
      {statusSlot ? createPortal(feedback, statusSlot) : feedback}
      <Button
        placement="agent-composer__submit agent-composer__submit--stop"
        variant="primary"
        icon={<IconStopFill16 />}
        aria-label={control.inProgress ? 'Stopping response' : 'Stop response'}
        aria-describedby={description || undefined}
        title={control.notice ?? `${action}. ${RESPONSE_STOP_COMMAND_NOTICE}`}
        disabled={!control.enabled}
        onClick={onStop}
      />
    </>
  );
}
