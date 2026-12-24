import { useState } from 'react';
import { useRetryCooldown } from '../vocabulary/useRetryCooldown';
import { Alert } from './Alert';
import { Button } from './Button';
import { focusLostToDocument } from './focus';
import { IconCloseOutline16 } from './icons';
import { isFocusAvailable, recoverFocus } from './plate';
import { RetryButton } from './RetryButton';

type Feedback = { readonly subject: string } & (
  | { readonly state: 'idle'; readonly message?: string }
  | { readonly state: 'sending' }
  | { readonly state: 'done'; readonly message?: string }
  | { readonly state: 'refused'; readonly message: string; readonly retryAt?: number }
  | {
      readonly state: 'uncertain';
      readonly message: string;
      readonly retryAt?: number;
      readonly working?: boolean;
      readonly held?: boolean;
      readonly check?: () => void;
      readonly repeat?: () => void;
      readonly restart?: () => void;
    }
);

/**
 * The message takes the focus if the button or field that led to it is gone or disabled. A held
 * button keeps it. Firefox and WebKit still name a disabled element as the active one here and
 * drop the focus later.
 */
function takeLostFocus(message: HTMLElement | null) {
  const active = document.activeElement;
  const isLost = active instanceof HTMLElement && !isFocusAvailable(active);
  if (isLost || focusLostToDocument()) recoverFocus(message);
}

/** If the button that led here is gone, the message is a new element, which takes the focus. */
const kindOf = (command: Feedback) =>
  command.state === 'uncertain' && !command.check && !command.repeat ? 'last' : command.state;

/**
 * The safe answer stands first and keeps its place, because a person may still be pressing it when
 * "Start again" appears. That one gives up the protection of the key, so it is quiet.
 */
function Answers({ question }: { readonly question: Extract<Feedback, { state: 'uncertain' }> }) {
  const { subject, check, repeat, restart, working = false, held = false, retryAt } = question;
  const safe = check ?? repeat;
  return (
    <>
      {safe ? (
        <RetryButton
          subject={subject}
          label={check ? 'Check status' : 'Try again'}
          onRetry={safe}
          working={working}
          held={held}
          retryAt={retryAt}
        />
      ) : null}
      {restart ? (
        <Button
          size="sm"
          variant="ghost"
          aria-label={`Start again: ${subject}`}
          held={held || working}
          onClick={restart}
        >
          Start again
        </Button>
      ) : null}
    </>
  );
}

/**
 * The one way to say what became of a command. It keeps two failures apart. After a refusal
 * nothing happened, so the page's own button can give the command again. Without an answer it may
 * have happened. Then "Check status" only looks, and "Try again" repeats the same request. After
 * one attempt without a result, "Start again" ends the question, once the person has looked.
 */
export function CommandFeedback({
  command,
  placement,
  onDismiss,
}: {
  readonly command: Feedback;
  readonly placement?: string;
  /**
   * Lets a person take a result away, on a page that would show it until it closes. An open
   * question stays, and so does a refusal until the time that the server stated.
   */
  readonly onDismiss?: () => void;
}) {
  const kind = kindOf(command);
  // An old question must not take the focus when a page opens. Every other state is news.
  const [old] = useState(command.state === 'uncertain' ? kind : undefined);
  const waiting = useRetryCooldown(command.state === 'refused' ? command.retryAt : undefined);
  if (command.state === 'sending' || !command.message) return null;
  const tones = { idle: 'info', done: 'success', refused: 'error', uncertain: 'warning' } as const;
  return (
    <Alert
      // Each kind is a new announcement.
      key={kind}
      ref={old === kind ? undefined : takeLostFocus}
      tabIndex={-1}
      tone={tones[command.state]}
      placement={placement}
      actionsBelow={command.state === 'uncertain'}
      actions={
        command.state === 'uncertain' ? (
          <Answers question={command} />
        ) : onDismiss && !waiting ? (
          <Button
            size="sm"
            variant="ghost"
            icon={<IconCloseOutline16 />}
            aria-label={`Dismiss: ${command.subject}`}
            onClick={onDismiss}
          />
        ) : null
      }
    >
      {command.message}
    </Alert>
  );
}
