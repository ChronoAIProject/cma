import { useEffect, useId, useRef, useState, type Ref } from 'react';
import type { DocumentsClient, DocumentView, DocumentComment } from '../api/documents';
import { DocumentError } from '../api/documents';
import { Button } from '../ui/Button';
import { IconCloseOutline16 } from '../ui/icons';
import { useFocusRecovery } from '../ui/focus/useFocusRecovery';
import { Alert } from '../ui/Alert';
import { presenceAttributes, usePresence } from '../ui/Presence';

const MAX_COMMENT_BYTES = 8192;

export function DocumentComments({
  client,
  open,
  document,
  viewer,
  shareToken,
  onUpdated,
  onClose,
  panelRef,
}: {
  readonly client: DocumentsClient;
  readonly open: boolean;
  readonly document: DocumentView;
  readonly viewer: string;
  readonly shareToken?: string;
  readonly onUpdated: (document: DocumentView) => void;
  readonly onClose: () => void;
  readonly panelRef?: Ref<HTMLElement>;
}) {
  const { present, exiting } = usePresence(open);
  const [wasOpen, setWasOpen] = useState(open);
  const [comments, setComments] = useState<readonly DocumentComment[]>([]);
  const [text, setText] = useState('');
  const lengthErrorId = useId();
  const body = text.trim();
  const exceedsLimit = new TextEncoder().encode(body).length > MAX_COMMENT_BYTES;
  const [readError, setReadError] = useState<string>();
  const [postError, setPostError] = useState<string>();
  const [loading, setLoading] = useState(true);
  const [busy, setBusy] = useState(false);
  const [reload, setReload] = useState(0);
  const [cursor, setCursor] = useState<string>();
  const [next, setNext] = useState<string | null>(null);
  const [intent, setIntent] = useState<{ key: string; text: string; revision: number }>();
  // Start a fresh read on reopen while retaining the composer and any pending post.
  if (open !== wasOpen) {
    setWasOpen(open);
    if (open) {
      setComments([]);
      setCursor(undefined);
      setNext(null);
      setLoading(true);
      setReadError(undefined);
    }
  }
  const composer = useRef<HTMLFormElement>(null);
  const input = useRef<HTMLTextAreaElement>(null);
  const { itemRef } = useFocusRecovery({
    rootRef: composer,
    keys: ['post'],
    fallbackRef: input,
    active: open && document.access !== 'read',
  });
  const request = useRef<AbortController | undefined>(undefined);
  useEffect(() => () => request.current?.abort(), []);
  useEffect(() => {
    if (!open) return;
    const read = new AbortController();
    void client
      .comments(document.id, { shareToken, cursor, signal: read.signal })
      .then(
        (page) => {
          if (read.signal.aborted) return;
          setComments((old) =>
            cursor
              ? [
                  ...old,
                  ...page.items.filter((item) => !old.some((comment) => comment.id === item.id)),
                ]
              : page.items,
          );
          setNext(page.next);
          setReadError(undefined);
        },
        (cause) => {
          if (!read.signal.aborted)
            setReadError(cause instanceof Error ? cause.message : 'Comments could not be loaded.');
        },
      )
      .finally(() => {
        if (!read.signal.aborted) setLoading(false);
      });
    return () => read.abort();
  }, [client, document.id, shareToken, cursor, reload, open]);
  const post = async () => {
    if (!open || request.current || document.access === 'read' || !body || exceedsLimit) return;
    const retained = intent ?? {
      key: crypto.randomUUID(),
      text: body,
      revision: document.source_revision,
    };
    const mutation = new AbortController();
    request.current = mutation;
    setBusy(true);
    setIntent(retained);
    if (intent === undefined) setPostError(undefined);
    try {
      const value = await client.comment(
        document.id,
        { body: retained.text, document_revision: retained.revision },
        { idempotencyKey: retained.key, signal: mutation.signal, shareToken },
      );
      if (mutation.signal.aborted) return;
      onUpdated(value.document);
      setPostError(undefined);
      setIntent(undefined);
      setText('');
      setCursor(undefined);
      setReload((value) => value + 1);
    } catch (cause) {
      if (!mutation.signal.aborted) {
        if (cause instanceof DocumentError && cause.status >= 400 && cause.status < 500)
          setIntent(undefined);
        setPostError(
          cause instanceof Error
            ? cause.message
            : 'Comment could not be confirmed. Retry the same request.',
        );
      }
    } finally {
      request.current = undefined;
      if (!mutation.signal.aborted) setBusy(false);
    }
  };
  if (!present) return null;
  return (
    <section
      ref={panelRef}
      className="document-comments"
      aria-label="Document comments"
      {...presenceAttributes(exiting)}
    >
      <header>
        <h2>Comments</h2>
        <Button
          size="sm"
          variant="ghost"
          icon={<IconCloseOutline16 />}
          aria-label="Close comments"
          onClick={onClose}
        />
      </header>
      <div className="document-comments__list">
        {loading ? (
          <p role="status">Loading comments…</p>
        ) : comments.length === 0 ? (
          <p>No comments yet.</p>
        ) : null}
        {comments.map((comment) => (
          <article key={comment.id} className="document-comment">
            <header>
              <strong>{comment.author_subject === viewer ? 'You' : comment.author_subject}</strong>
              <small>Version {comment.document_revision}</small>
            </header>
            <p>{comment.body}</p>
            <time dateTime={comment.created_at}>
              {new Date(comment.created_at).toLocaleString()}
            </time>
          </article>
        ))}
        {next ? (
          <Button size="sm" onClick={() => setCursor(next)}>
            More comments
          </Button>
        ) : null}
        {readError ? (
          <Alert
            tone="error"
            actions={
              <Button size="sm" onClick={() => setReload((value) => value + 1)}>
                Retry loading
              </Button>
            }
          >
            {readError}
          </Alert>
        ) : null}
      </div>
      {document.access === 'read' ? (
        <p className="document-comments__notice">You have view access to this document.</p>
      ) : (
        <form
          ref={composer}
          tabIndex={-1}
          className="document-comments__form"
          onSubmit={(event) => {
            event.preventDefault();
            void post();
          }}
        >
          <textarea
            ref={input}
            aria-label="Add a comment"
            placeholder="Add a comment…"
            value={text}
            aria-invalid={exceedsLimit || undefined}
            aria-describedby={exceedsLimit ? lengthErrorId : undefined}
            disabled={busy || intent !== undefined}
            onChange={(event) => setText(event.target.value)}
          />
          {exceedsLimit ? (
            <p id={lengthErrorId} role="alert">
              Shorten your comment to 8 KiB or less.
            </p>
          ) : null}
          {postError ? <Alert tone="error">{postError}</Alert> : null}
          <Button
            ref={itemRef('post')}
            type="submit"
            size="sm"
            variant="primary"
            aria-disabled={busy || undefined}
            disabled={!body || exceedsLimit}
          >
            {busy ? 'Posting…' : intent ? 'Retry comment' : 'Comment'}
          </Button>
        </form>
      )}
    </section>
  );
}
