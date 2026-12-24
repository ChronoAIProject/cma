import { useState, type ReactNode } from 'react';
import { readFailureSentence } from '../vocabulary/errors';
import { Alert } from './Alert';
import { AsyncStatus } from './AsyncStatus';
import { focusWhenUnclaimed } from './focusWhenUnclaimed';
import { RetryButton } from './RetryButton';
import { SkeletonRows } from './Skeleton';

interface Problem {
  readonly error: Error;
  readonly retryAt?: number;
}

type RefusalStatus = 401 | 403 | 404 | 410;

/** What `useRead` returns, as far as its display needs it. */
type Reading<T> = (
  | { readonly state: 'loading' }
  | {
      readonly state: 'ready';
      readonly value: T;
      readonly fresh: boolean;
      readonly problem?: Problem;
    }
  | { readonly state: 'refused'; readonly status: RefusalStatus; readonly error: Error }
  | { readonly state: 'failed'; readonly problem: Problem }
) & { readonly refresh: () => Promise<boolean> };

const refusals: Record<RefusalStatus, { title: (what: string) => string; text?: string }> = {
  401: {
    title: (what) => `Sign in again to see the ${what}.`,
    text: 'Your sign-in has expired. Reload the page to sign in again.',
  },
  // The server says what this account can do about it.
  403: { title: (what) => `Your account cannot open the ${what}.` },
  404: {
    title: (what) => `The ${what} could not be found.`,
    text: 'It may have been deleted, or your account cannot open it.',
  },
  410: {
    title: (what) => `The ${what} can no longer be opened.`,
    text: 'It was deleted or has expired.',
  },
};

// The note must not move what the user is looking at, but they have to see it on a long page.
const noteStyle = { position: 'sticky', bottom: 8, marginTop: 8 } as const;

/** The only place that decides how a read looks while it loads, is refused or fails. */
export function ReadView<T>({
  reading,
  what,
  children,
}: {
  readonly reading: Reading<T>;
  /** The content in lower case, to complete "The … could not be loaded". */
  readonly what: string;
  /** Hold every operation on the value while it is not `fresh`. */
  readonly children: (value: T, fresh: boolean) => ReactNode;
}) {
  // The state whose retry button has keyboard focus. The button disappears once an answer
  // arrives, also one that the user did not ask for, and focus must not disappear with it.
  const [focused, setFocused] = useState<'failed' | 'ready'>();
  const [unanswered, setUnanswered] = useState(0);

  if (reading.state === 'loading') return <SkeletonRows label={`Loading ${what}`} />;

  if (reading.state === 'refused') {
    const { title, text } = refusals[reading.status];
    return (
      <Alert
        tone="warning"
        title={title(what)}
        ref={focused && focusWhenUnclaimed}
        tabIndex={focused && -1}
        onBlur={() => setFocused(undefined)}
      >
        {text ?? readFailureSentence(reading.error)}
      </Alert>
    );
  }

  const { state, problem } = reading;
  const retry = async () => {
    // The same words again would be silent, although the user asked.
    if (!(await reading.refresh())) setUnanswered((count) => count + 1);
  };
  const reason = problem && (
    <span key={unanswered}>{readFailureSentence(problem.error, problem.retryAt)}</span>
  );
  const actions = <RetryButton subject={what} onRetry={retry} retryAt={problem?.retryAt} />;
  const focus = { onFocus: () => setFocused(state), onBlur: () => setFocused(undefined) };

  if (state === 'failed')
    return (
      <Alert {...focus} tone="error" title={`The ${what} could not be loaded.`} actions={actions}>
        {reason}
      </Alert>
    );

  const answered = (place: typeof focused) =>
    problem || focused !== place ? null : (
      <span className="sr-only" tabIndex={-1} ref={focusWhenUnclaimed} onBlur={focus.onBlur}>
        The {what} loaded.
      </span>
    );
  return (
    <>
      {answered('failed')}
      {children(reading.value, reading.fresh)}
      {problem ? (
        <div style={noteStyle}>
          <Alert {...focus} tone="warning" live={false} actions={actions}>
            <AsyncStatus as="span" live="polite">
              The {what} could not be refreshed. {reason}
            </AsyncStatus>
          </Alert>
        </div>
      ) : null}
      {answered('ready')}
    </>
  );
}
