import { AsyncStatus } from '../ui/AsyncStatus';
import { useId, useRef, useState, type Ref } from 'react';
import type {
  DocumentsClient,
  DocumentView,
  DocumentComment,
  DocumentMutation,
} from '../api/documents';
import { DocumentError } from '../api/documents';
import { Button } from '../ui/Button';
import { IconCloseOutline16 } from '../ui/icons';
import { useFocusRecovery } from '../ui/focus/useFocusRecovery';
import { Alert } from '../ui/Alert';
import { presenceAttributes, usePresence } from '../ui/Presence';
import sizing from '../ui/AutosizeTextarea.module.css';
import styles from './DocumentComments.module.css';

import { useDocumentQuery } from '../data/documents/query';
import {
  useDocumentCommand,
  useDocumentOperation,
  useDocumentRequest,
} from '../data/documents/requests';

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
  const [retainedComments, setComments] = useState<readonly DocumentComment[]>([]);
  const [text, setText] = useState('');
  const lengthErrorId = useId();
  const body = text.trim();
  const exceedsLimit = new TextEncoder().encode(body).length > MAX_COMMENT_BYTES;
  const [readError, setReadError] = useState<string>();
  const [postError, setPostError] = useState<string>();
  const [loading, setLoading] = useState(true);
  const { isPending: busy, mutateAsync: perform } = useDocumentOperation();
  const [reload, setReload] = useState(0);
  const [cursor, setCursor] = useState<string>();
  const [next, setNext] = useState<string | null>(null);
  const [intent, setIntent] = useState<{ key: string; text: string; revision: number }>();
  // Start a fresh read on reopen while retaining the composer and any pending post.
  if (open !== wasOpen) {
    setWasOpen(open);
    if (open) {
      setReload((previous) => previous + 1);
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
  const request = useDocumentRequest(client, document.id, viewer, shareToken);
  const runComment = useDocumentCommand<DocumentMutation>();
  const read = useDocumentQuery(
    client,
    ['comments', document.id, cursor, reload],
    open && wasOpen
      ? (signal) => client.comments(document.id, { shareToken, cursor, signal })
      : undefined,
    viewer,
  );
  const comments = read.enabled ? retainedComments : [];
  const { data: page, error: queryError, pending: queryPending } = read;
  const [lastRead, setLastRead] = useState({ cursor, page, queryError, queryPending });
  if (
    lastRead.cursor !== cursor ||
    lastRead.page !== page ||
    lastRead.queryError !== queryError ||
    lastRead.queryPending !== queryPending
  ) {
    setLastRead({ cursor, page, queryError, queryPending });
    setLoading(queryPending);
    if (page) {
      setComments((old) =>
        cursor
          ? [...new Map([...old, ...page.items].map((item) => [item.id, item])).values()]
          : page.items,
      );
      setNext(page.next);
      setReadError(undefined);
    } else if (queryError) {
      if (queryError instanceof DocumentError && [401, 403, 404, 410].includes(queryError.status)) {
        setComments([]);
        setNext(null);
      }
      setReadError(
        queryError instanceof Error ? queryError.message : 'Comments could not be loaded.',
      );
    }
  }
  const post = async () => {
    if (!open || request.pending() || document.access === 'read' || !body || exceedsLimit) return;
    const retained = intent ?? {
      key: crypto.randomUUID(),
      text: body,
      revision: document.source_revision,
    };
    const mutation = request.begin();
    if (!mutation) return;
    setIntent(retained);
    if (intent === undefined) setPostError(undefined);
    await perform(async () => {
      try {
        const value = await runComment(
          (options) =>
            client.comment(
              document.id,
              { body: retained.text, document_revision: retained.revision },
              { ...options, shareToken },
            ),
          mutation.signal,
          retained.key,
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
        mutation.finish();
      }
    });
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
          <AsyncStatus kind="loading" message="Loading comments…" />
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
          <div className="document-comments__more">
            <Button variant="outline" size="sm" onClick={() => setCursor(next)}>
              More comments
            </Button>
          </div>
        ) : null}
        {readError ? (
          <Alert
            tone="error"
            actions={
              <Button variant="outline" size="sm" onClick={() => setReload((value) => value + 1)}>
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
          <div className={`${sizing.insetPanel} ${styles.draftPanel}`}>
            <textarea
              className={sizing.endInset}
              ref={input}
              aria-label="Add a comment"
              placeholder="Add a comment…"
              value={text}
              aria-invalid={exceedsLimit || undefined}
              aria-describedby={exceedsLimit ? lengthErrorId : undefined}
              disabled={busy || intent !== undefined}
              onChange={(event) => setText(event.target.value)}
            />
          </div>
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
