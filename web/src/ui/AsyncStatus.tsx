import { useEffect, useState, type ReactElement } from 'react';
import { Alert } from './Alert';

export type AsyncStatusState =
  | { readonly kind: 'idle' }
  | { readonly kind: 'pending'; readonly message: string }
  | { readonly kind: 'success'; readonly message: string }
  | { readonly kind: 'empty'; readonly message: string }
  | { readonly kind: 'error'; readonly message: string };

export interface AsyncStatusProps {
  readonly id: string;
  readonly state: AsyncStatusState;
  readonly eventKey: string;
  readonly presentation?: 'visible' | 'sr-only';
}

export function AsyncStatus({
  id,
  state,
  eventKey,
  presentation = 'visible',
}: AsyncStatusProps): ReactElement {
  const message = state.kind === 'idle' ? '' : state.message;
  const key = JSON.stringify([eventKey, state.kind, message]);
  const [announcement, setAnnouncement] = useState({ key, published: false });
  if (announcement.key !== key) setAnnouncement({ key, published: false });

  // Give the empty live regions a DOM commit of their own. A new event can
  // publish the same words again, and a superseded event can never publish late.
  useEffect(() => {
    if (!message) return;
    const timer = window.setTimeout(() => setAnnouncement({ key, published: true }), 0);
    return () => window.clearTimeout(timer);
  }, [key, message]);

  const published = announcement.key === key && announcement.published;
  const error = state.kind === 'error';
  const visible = presentation === 'visible';
  const content = published ? (
    visible ? (
      <Alert live={false} tone={error ? 'error' : state.kind === 'success' ? 'success' : 'info'}>
        {message}
      </Alert>
    ) : (
      message
    )
  ) : null;

  return (
    <>
      <div
        id={id}
        role="status"
        aria-live="polite"
        aria-atomic="true"
        className={published && visible && !error ? undefined : 'sr-only'}
      >
        {error ? null : content}
      </div>
      <div
        id={`${id}-error`}
        role="alert"
        aria-atomic="true"
        className={published && visible && error ? undefined : 'sr-only'}
      >
        {error ? content : null}
      </div>
    </>
  );
}
