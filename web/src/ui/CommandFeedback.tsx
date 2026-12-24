import { useState } from 'react';
import { useRetryCooldown } from '../vocabulary/useRetryCooldown';
import { Alert } from './Alert';
import { Button } from './Button';
import { focusLostToDocument } from './focus';
import { IconCloseOutline16 } from './icons';
import { isFocusAvailable, recoverFocus } from './plate';
import { RetryButton } from './RetryButton';

/** An open question has exactly one button. */
type Question =
  | {
      readonly check: () => void;
      readonly repeat?: undefined;
      readonly restart?: undefined;
    }
  | { readonly repeat: () => void; readonly check?: undefined; readonly restart?: undefined }
  | { readonly restart: () => void; readonly check?: undefined; readonly repeat?: undefined };

type Feedback = { readonly subject: string } & (
  | { readonly state: 'idle'; readonly message?: string }
  | { readonly state: 'sending' }
  | { readonly state: 'done'; readonly message?: string }
  | { readonly state: 'refused'; readonly message: string; readonly retryAt?: number }
  | ({
      readonly state: 'uncertain';
      readonly message: string;
      readonly retryAt?: number;
      readonly working?: boolean;
      readonly held?: boolean;
    } & Question)
);

function buttonOf(question: Question) {
  if (question.check) return { label: 'Check status', press: question.check };
  if (question.repeat) return { label: 'Try again', press: question.repeat };
  return { label: 'Start again', press: question.restart };
}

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

/**
 * "Start again" gives up the protection of the key. It gets a message and a button of its own, so
 * that a second press or a held key that was meant for the earlier button cannot reach it.
 */
const kindOf = (command: Feedback) =>
  command.state === 'uncertain' && command.restart ? 'restart' : command.state;

/**
 * The one way to say what became of a command. It keeps two failures apart. After a refusal
 * nothing happened, so the page's own button can give the command again. Without an answer it may
 * have happened. Then "Check status" only looks, and "Try again" repeats the same request. If
 * neither can tell any more, "Start again" ends the question after the person has looked.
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
  const button = command.state === 'uncertain' ? buttonOf(command) : undefined;
  return (
    <Alert
      // Each kind is a new announcement.
      key={kind}
      ref={old === kind ? undefined : takeLostFocus}
      tabIndex={-1}
      tone={tones[command.state]}
      placement={placement}
      actions={
        command.state === 'uncertain' && button ? (
          <RetryButton
            subject={command.subject}
            label={button.label}
            onRetry={button.press}
            working={command.working ?? false}
            held={command.held}
            retryAt={command.retryAt}
          />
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
