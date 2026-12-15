import {
  createContext,
  useContext,
  useEffect,
  useId,
  useRef,
  useState,
  type ReactNode,
} from 'react';
import { createPortal } from 'react-dom';
import { Button } from '../ui/Button';
import { IconStopFill16 } from '../ui/icons';
import type { ResponseControlAvailability } from './controlReadiness';
import { RESPONSE_STOP_COMMAND_NOTICE } from './stopAgentCopy';
import type { StopRequestState } from './transport/controlStatus';
import { stopStatusText, type StopDisplay } from './transport/stopPresentation';

const StopHintHost = createContext<HTMLSpanElement | null>(null);
const RegisterStopHintHost = createContext<((target: HTMLSpanElement | null) => void) | null>(null);

export function StopHintProvider({ children }: { readonly children: ReactNode }) {
  const [target, register] = useState<HTMLSpanElement | null>(null);
  return (
    <RegisterStopHintHost value={register}>
      <StopHintHost value={target}>{children}</StopHintHost>
    </RegisterStopHintHost>
  );
}

export function StopHintTarget() {
  const register = useContext(RegisterStopHintHost);
  return register ? <span ref={register} /> : null;
}

function DelayedStopHint() {
  const [visible, setVisible] = useState(false);
  useEffect(() => {
    const timer = setTimeout(() => setVisible(true), 400);
    return () => clearTimeout(timer);
  }, []);
  return visible ? (
    <>
      {' · '}
      <span>Checking Stop...</span>
    </>
  ) : null;
}

export interface ResponseStopState {
  readonly turn?: string;
  readonly request?: StopRequestState;
  readonly statusInConversation?: boolean;
  readonly presentation?: StopDisplay;
}

const notices: Record<Exclude<ResponseControlAvailability, 'available'>, string> = {
  checking: 'Checking response controls…',
  'checking-access': 'Checking Agent access…',
  'check-failed': 'Could not verify Stop for this response.',
  inactive: 'This response is no longer active.',
  unsupported: 'This Agent’s runtime does not support stopping this response.',
  unbound: 'Stop is unavailable because this turn has no bound response.',
  denied: 'Only the owner can stop this response.',
};

export function useResponseStop({
  running,
  availability,
  busy,
  stopping,
  state,
  onStop,
}: {
  running: boolean;
  availability: ResponseControlAvailability;
  busy: boolean;
  stopping: boolean;
  state?: ResponseStopState;
  onStop: () => void | Promise<void>;
}) {
  const pending = useRef(false);
  const [submitting, setSubmitting] = useState<{ turn?: string }>();
  const request =
    stopping || (submitting !== undefined && submitting.turn === state?.turn)
      ? 'stopping'
      : state?.request;
  const canShowRequest = availability !== 'checking-access' && availability !== 'denied';
  const inProgress = request === 'stopping' && canShowRequest;
  const enabled = running && availability === 'available' && !busy && !request;
  const presentation =
    canShowRequest && !state?.statusInConversation ? state?.presentation : undefined;
  const notice =
    stopStatusText(presentation, running) ??
    (inProgress
      ? 'Stopping…'
      : request === 'checking-request' && canShowRequest
        ? 'Checking Stop request…'
        : availability !== 'available'
          ? notices[availability]
          : busy
            ? 'Another Agent action is pending.'
            : undefined);
  const stop = () => {
    if (!enabled || pending.current) return;
    pending.current = true;
    setSubmitting({ turn: state?.turn });
    const finish = () => {
      pending.current = false;
      setSubmitting(undefined);
    };
    try {
      void Promise.resolve(onStop()).then(finish, finish);
    } catch {
      // The controller owns the error and retained command recovery.
      finish();
    }
  };
  const onCheckStatus =
    presentation && 'onCheckStatus' in presentation && presentation.phase !== 'waiting'
      ? presentation.onCheckStatus
      : undefined;
  return {
    enabled,
    inProgress,
    checking: running && availability === 'checking' && !request && !state?.presentation,
    turn: state?.turn,
    notice,
    stop,
    onCheckStatus,
    statusInConversation: state?.statusInConversation,
  };
}

export function ResponseStop({
  control,
  shortcut,
  statusSlot,
}: {
  control: ReturnType<typeof useResponseStop>;
  shortcut: boolean;
  statusSlot?: HTMLDivElement | null;
}) {
  const id = useId();
  const scopeId = `${id}-scope`;
  const target = useContext(StopHintHost);
  const hint = control.notice ?? (shortcut ? 'Esc to stop' : undefined);
  const hiddenHint =
    control.checking ||
    (control.statusInConversation &&
      (control.inProgress || control.notice === 'Checking Stop request…'));
  const description = [hint && id, control.enabled && scopeId].filter(Boolean).join(' ');
  const action = shortcut ? 'Stop response (Esc)' : 'Stop response';
  const feedback = (
    <>
      {hint ? (
        <span
          id={id}
          className={hiddenHint || !control.notice ? 'sr-only' : 'agent-composer__stop-hint'}
          role={control.notice && !hiddenHint ? 'status' : undefined}
        >
          {hint}
        </span>
      ) : null}
      {control.onCheckStatus ? (
        <Button size="sm" onClick={control.onCheckStatus}>
          Check status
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
      {control.checking && target ? createPortal(<DelayedStopHint />, target, control.turn) : null}
      <div className="agent-composer__actions">
        <Button
          placement="agent-composer__submit agent-composer__submit--stop"
          variant="primary"
          icon={<IconStopFill16 />}
          aria-label={control.inProgress ? 'Stopping response' : 'Stop response'}
          aria-describedby={description || undefined}
          title={control.notice ?? `${action}. ${RESPONSE_STOP_COMMAND_NOTICE}`}
          disabled={!control.enabled}
          onClick={control.stop}
        />
      </div>
    </>
  );
}
