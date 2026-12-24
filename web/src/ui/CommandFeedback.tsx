import { useState } from 'react';
import { Alert } from './Alert';
import { focusLostToDocument } from './focus';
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
  | { readonly state: 'refused'; readonly message: string }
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
 * The one way to say what became of a command. It keeps two failures apart. After a refusal
 * nothing happened, so the page's own button can give the command again. Without an answer it may
 * have happened. Then "Check status" only looks, and "Try again" repeats the same request. If
 * neither can tell any more, "Start again" ends the question after the person has looked.
 */
export function CommandFeedback({
  command,
  placement,
}: {
  readonly command: Feedback;
  readonly placement?: string;
}) {
  // An old question must not take the focus when a page opens. Every other state is news.
  const [old] = useState(command.state === 'uncertain');
  if (command.state === 'sending' || !command.message) return null;
  const tones = { idle: 'info', done: 'success', refused: 'error', uncertain: 'warning' } as const;
  const button = command.state === 'uncertain' ? buttonOf(command) : undefined;
  return (
    <Alert
      // Each state is a new announcement.
      key={command.state}
      ref={old && command.state === 'uncertain' ? undefined : takeLostFocus}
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
        ) : null
      }
    >
      {command.message}
    </Alert>
  );
}
