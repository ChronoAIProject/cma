import { useState } from 'react';
import { Alert } from './Alert';
import { focusLostToDocument } from './focus';
import { recoverFocus } from './plate';
import { RetryButton } from './RetryButton';

type Feedback = { readonly subject: string } & (
  | { readonly state: 'idle' }
  | { readonly state: 'sending' }
  | { readonly state: 'done'; readonly message?: string }
  | { readonly state: 'refused'; readonly message: string }
  | {
      readonly state: 'uncertain';
      readonly message: string;
      readonly retryAt?: number;
      readonly working?: boolean;
      readonly check?: () => void;
      readonly repeat?: () => void;
    }
);

/** The message takes the focus if the button that led to it is gone. */
function takeLostFocus(message: HTMLElement | null) {
  if (focusLostToDocument()) recoverFocus(message);
}

/**
 * The one way to say what became of a command. It keeps two failures apart. After a refusal
 * nothing happened, so the page's own button can give the command again. Without an answer it may
 * have happened. Then "Check status" only looks, and "Try again" repeats the same request.
 */
export function CommandFeedback({
  command,
  placement,
}: {
  readonly command: Feedback;
  readonly placement?: string;
}) {
  // Only an old question can be there when a page opens. Every other state follows a press.
  const [old] = useState(command.state === 'uncertain');
  if (command.state === 'idle' || command.state === 'sending' || !command.message) return null;
  const settle = command.state === 'uncertain' ? (command.check ?? command.repeat) : undefined;
  const tones = { done: 'success', refused: 'error', uncertain: 'warning' } as const;
  return (
    <Alert
      // Each state is a new announcement.
      key={command.state}
      ref={old && command.state === 'uncertain' ? undefined : takeLostFocus}
      tabIndex={-1}
      tone={tones[command.state]}
      placement={placement}
      actions={
        command.state === 'uncertain' && settle ? (
          <RetryButton
            subject={command.subject}
            label={command.check ? 'Check status' : 'Try again'}
            onRetry={settle}
            working={command.working ?? false}
            retryAt={command.retryAt}
          />
        ) : null
      }
    >
      {command.message}
    </Alert>
  );
}
