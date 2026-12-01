import { lazy, Suspense, useEffect, useId, useLayoutEffect, useRef, useState } from 'react';
import { DocumentError, type DocumentsClient, type DocumentView } from '../api/documents';
import type { AppRoute } from '../routing/routes';
import { DocumentNavigationGuard } from './DocumentNavigationGuard';
import { Button } from '../ui/Button';
import { Alert } from '../ui/Alert';
import { Modal } from '../ui/Modal';
import { SkeletonRows } from '../ui/Skeleton';
import { usePresence } from '../ui/Presence';
import { IconChevronLeftOutline14, IconShareOutline16, IconDownloadOutline16 } from '../ui/icons';
import { DocumentComments } from './DocumentComments';
import { DocumentDeletion } from './DocumentDeletion';
import { DocumentSharing } from './DocumentSharing';
import { DocumentSaveButton, DocumentSaveNotice } from './DocumentSaveNotice';
import { DocumentLimitNotice } from './DocumentLimitNotice';
import { downloadDocumentDraft } from './documentDownload';
import * as documentLimits from './documentLimits';
import { documentDraft, retainDocumentDraft, type DocumentSaveIntent } from './drafts';
import { readDocumentShareToken, retainDocumentShareToken } from './shareToken';
import { ownsSavedDocument } from './savedExport';
import { savedDocumentExportEnabled } from './savedExportFeature';
import { useSavedDocumentExport } from './useSavedDocumentExport';
const RichDocumentEditor = lazy(() => import('./RichDocumentEditor'));
interface Loaded {
  readonly document: DocumentView;
  readonly markdown: string;
  readonly baseSourceRevision: number;
}

interface DocumentPageProps {
  readonly client: DocumentsClient;
  readonly id: string;
  readonly viewer: string;
  readonly onNavigate: (route: AppRoute) => void;
}

export function DocumentPage(props: DocumentPageProps) {
  return <DocumentPageContent key={`${props.viewer}/${props.id}`} {...props} />;
}

function DocumentPageContent({ client, id, viewer, onNavigate }: DocumentPageProps) {
  const [shareToken] = useState(() => readDocumentShareToken(id));
  const [loaded, setLoaded] = useState<Loaded>();
  const [error, setError] = useState<string>();
  const [limit, setLimit] = useState<documentLimits.DocumentRefusal>();
  const [revision, setRevision] = useState(0);
  const [title, setTitle] = useState('');
  const [markdown, setMarkdown] = useState('');
  const [commentsOpen, setCommentsOpen] = useState(false);
  const [preview, setPreview] = useState(false);
  const commentsPresence = usePresence(commentsOpen);
  const [shareOpen, setShareOpen] = useState(false);
  const [discardOpen, setDiscardOpen] = useState(false);
  const [conflict, setConflict] = useState(false);
  const [busy, setBusy] = useState(false);
  const [intent, setIntent] = useState<DocumentSaveIntent>();
  const loadRequest = useRef<AbortController | undefined>(undefined);
  const mutation = useRef<AbortController | undefined>(undefined);
  const titleInput = useRef<HTMLInputElement>(null);
  const exportButton = useRef<HTMLButtonElement>(null);
  const reloadButton = useRef<HTMLButtonElement>(null);
  const focusReloadAfterExport = useRef(false);
  const exportHelp = useId();
  const exportEnabled = savedDocumentExportEnabled();
  const canExport =
    exportEnabled && loaded?.document.id === id && ownsSavedDocument(loaded.document, viewer);
  const owner = loaded?.document.access === 'owner';
  const dirty = owner && (title !== loaded.document.title || markdown !== loaded.markdown);
  const canChange = owner && !preview && !busy && !conflict;
  const oversized = dirty && documentLimits.sourceExceedsLimit(markdown);
  const visibleLimit = oversized ? { limit: 'content-size' as const, reasons: [] } : limit;
  const canSave =
    canChange &&
    (intent !== undefined ||
      (dirty &&
        title.trim().length > 0 &&
        new TextEncoder().encode(title.trim()).length <= 240 &&
        (markdown.trim().length > 0 || markdown === loaded.markdown) &&
        !oversized));
  const revoke = () => {
    loadRequest.current?.abort();
    mutation.current?.abort();
    cancelExport();
    retainDocumentDraft(viewer, id);
    setLoaded(undefined);
    setTitle('');
    setMarkdown('');
    setIntent(undefined);
    setLimit(undefined);
    setBusy(false);
    setShareOpen(false);
    setDiscardOpen(false);
  };
  const { announcement, exporting, exportSaved, cancelExport } = useSavedDocumentExport({
    client,
    id,
    viewer,
    allowed: canExport && !busy && intent === undefined,
    onAccessLost: () => {
      focusReloadAfterExport.current = exportButton.current?.matches(':focus') ?? false;
      revoke();
    },
    onError: setError,
  });
  useLayoutEffect(() => {
    // The recovery action is mounted after the focused export control is removed.
    if (canExport || !focusReloadAfterExport.current || !reloadButton.current) return;
    focusReloadAfterExport.current = false;
    reloadButton.current.focus();
  }, [canExport, error]);
  useEffect(() => {
    retainDocumentShareToken(id);
  }, [id]);
  useEffect(() => () => mutation.current?.abort(), []);
  useEffect(() => {
    const request = new AbortController();
    loadRequest.current = request;
    void (async () => {
      const document = await client.read(id, { shareToken, signal: request.signal });
      if (request.signal.aborted) return;
      const source = await client.source(id, {
        shareToken,
        revision: document.source_revision,
        signal: request.signal,
      });
      if (request.signal.aborted) return;
      const retained = document.access === 'owner' ? documentDraft(viewer, id) : undefined;
      if (document.access !== 'owner') retainDocumentDraft(viewer, id);
      setLoaded({
        document,
        markdown: source.markdown,
        baseSourceRevision: retained?.sourceRevision ?? document.source_revision,
      });
      setTitle(retained?.title ?? document.title);
      setMarkdown(retained?.markdown ?? source.markdown);
      setIntent(retained?.saveIntent);
      setLimit(retained?.limit);
      setConflict(
        retained !== undefined &&
          !retained.saveIntent &&
          retained.sourceRevision !== document.source_revision,
      );
      setError(undefined);
    })().catch((cause) => {
      if (request.signal.aborted) return;
      const status = cause instanceof DocumentError ? cause.status : undefined;
      console.warn('Document read failed.', { status });
      // A missing document and an inaccessible document can share the same response.
      setError(
        status !== undefined && [400, 403, 404, 410].includes(status)
          ? 'Check the link or ask the sender for access.'
          : 'Try again in a moment.',
      );
    });
    return () => {
      request.abort();
      if (loadRequest.current === request) loadRequest.current = undefined;
    };
  }, [client, id, viewer, shareToken, revision]);
  useEffect(() => {
    if (!loaded || !owner) return;
    retainDocumentDraft(
      viewer,
      id,
      dirty || intent
        ? { title, markdown, sourceRevision: loaded.baseSourceRevision, saveIntent: intent, limit }
        : undefined,
    );
  }, [viewer, id, loaded, owner, dirty, title, markdown, intent, limit]);
  const save = async () => {
    if (mutation.current || !loaded || !canSave) return;
    const retained = intent ?? {
      key: crypto.randomUUID(),
      body: { title: title.trim(), markdown, expected_revision: loaded.document.revision },
    };
    const request = new AbortController();
    mutation.current = request;
    const submittedTitle = intent ? retained.body.title : title;
    setBusy(true);
    setIntent(retained);
    setError(undefined);
    setLimit(undefined);
    try {
      const document = await client.update(id, retained.body, {
        signal: request.signal,
        idempotencyKey: retained.key,
      });
      if (request.signal.aborted) return;
      setLoaded({
        document,
        markdown: retained.body.markdown,
        baseSourceRevision: document.source_revision,
      });
      setTitle((current) => (current === submittedTitle ? document.title : current));
      // FileReader may have inserted an image while this snapshot was saving.
      // Keep that newer local source; the acknowledged snapshot is the new baseline.
      setIntent(undefined);
    } catch (cause) {
      if (!request.signal.aborted) {
        if (cause instanceof DocumentError && [401, 403, 404].includes(cause.status)) revoke();
        if (cause instanceof DocumentError && documentLimits.documentWriteRefused(cause.status)) {
          setIntent(undefined);
          if (cause.status === 409) setConflict(true);
        }
        const refusal = documentLimits.documentRefusal(cause);
        if (refusal) {
          console.warn('Document save refused by a limit.', { limit: refusal.limit });
          setLimit(refusal);
        } else {
          setError(
            cause instanceof Error
              ? cause.message
              : 'Save could not be confirmed. Retry the same save.',
          );
        }
      }
    } finally {
      mutation.current = undefined;
      if (!request.signal.aborted) setBusy(false);
    }
  };
  const updateMetadata = (document: DocumentView) => {
    if (loaded && document.source_revision !== loaded.document.source_revision) {
      setConflict(true);
      setError(
        'This document changed. Your draft is retained; reload the latest version before saving.',
      );
      return;
    }
    setLoaded((current) => (current ? { ...current, document } : current));
  };
  const reloadLatest = () => {
    setLoaded(undefined);
    setError(undefined);
    setRevision((value) => value + 1);
  };
  const download = () => downloadDocumentDraft(title, markdown);
  return (
    <section className="document-workspace document-page" aria-label="Document">
      <DocumentNavigationGuard
        id={id}
        protectedChanges={Boolean(owner && (dirty || intent))}
        saving={intent !== undefined}
      />
      <header className="document-workspace__header document-page__header">
        <div className="document-page__heading">
          <Button
            size="sm"
            variant="ghost"
            icon={<IconChevronLeftOutline14 />}
            aria-label="Back to artifacts"
            onClick={() => onNavigate({ kind: 'artifacts' })}
          />
          {loaded ? (
            <input
              className="document-title document-page__title"
              aria-label="Document title"
              ref={titleInput}
              value={title}
              maxLength={240}
              disabled={!canChange}
              onChange={(event) => setTitle(event.target.value)}
            />
          ) : (
            <h1>{error ? 'Document unavailable' : 'Opening document'}</h1>
          )}
        </div>
        {loaded ? (
          <p className="document-page__subtitle">
            Artifacts · {owner ? (preview ? 'You’re previewing' : 'You’re editing') : 'Read only'}
          </p>
        ) : null}
        {loaded ? (
          <div className="document-page__controls">
            <span
              className="document-workspace__save-status document-page__save-status"
              role="status"
              data-dirty={dirty || undefined}
              data-unconfirmed={(intent !== undefined && !busy) || undefined}
            >
              {busy
                ? 'Saving…'
                : conflict
                  ? 'Version changed'
                  : intent
                    ? 'Save not confirmed'
                    : dirty
                      ? 'Unsaved changes'
                      : 'Saved'}
              {preview && dirty && !busy && !conflict ? (
                <>
                  {' · '}
                  <span>Switch to Edit to save</span>
                </>
              ) : null}
            </span>
            <div className="document-page__actions">
              {owner ? (
                <div className="document-workspace__mode" role="group" aria-label="Document mode">
                  <Button size="sm" aria-pressed={!preview} onClick={() => setPreview(false)}>
                    Edit
                  </Button>
                  <Button size="sm" aria-pressed={preview} onClick={() => setPreview(true)}>
                    Preview
                  </Button>
                </div>
              ) : null}
              <Button
                size="sm"
                aria-expanded={commentsOpen}
                onClick={() => setCommentsOpen(!commentsOpen)}
              >
                Comments
              </Button>
              {owner ? (
                <Button
                  size="sm"
                  icon={<IconShareOutline16 />}
                  disabled={busy || intent !== undefined}
                  onClick={() => setShareOpen(true)}
                >
                  Share
                </Button>
              ) : null}
              {canExport ? (
                <Button
                  size="sm"
                  ref={exportButton}
                  aria-describedby={exportHelp}
                  icon={<IconDownloadOutline16 />}
                  aria-disabled={exporting || busy || intent !== undefined}
                  onClick={() => void exportSaved()}
                >
                  {exporting ? 'Exporting saved JSON…' : 'Export saved document (JSON)'}
                </Button>
              ) : null}
              {owner ? (
                <DocumentDeletion
                  client={client}
                  document={loaded.document}
                  disabled={Boolean(dirty || busy || intent || conflict || exporting)}
                  onDeleted={() => onNavigate({ kind: 'artifacts' })}
                  onReload={reloadLatest}
                />
              ) : null}
              {owner ? (
                <DocumentSaveButton unavailable={!canSave} pending={!!intent} onSave={save} />
              ) : null}
            </div>
          </div>
        ) : null}
        {canExport ? (
          <p id={exportHelp} className="document-page__subtitle">
            Includes the latest saved Markdown and its SHA-256 checksum. Keep a downloaded copy for
            access after deletion.
          </p>
        ) : null}
      </header>
      {exportEnabled ? (
        <p
          className="sr-only"
          role="status"
          aria-label="Saved document export"
          aria-live="polite"
          aria-atomic="true"
        >
          {announcement}
        </p>
      ) : null}
      {owner && new TextEncoder().encode(title.trim()).length > 240 ? (
        <Alert tone="warning">Keep the document title within 240 bytes.</Alert>
      ) : null}
      {dirty && !intent && !conflict && visibleLimit ? (
        <DocumentLimitNotice {...visibleLimit} onDownload={download} />
      ) : null}
      {error && !intent ? (
        <Alert
          tone="error"
          actions={
            <>
              <Button
                size="sm"
                ref={reloadButton}
                onClick={() => (loaded && dirty ? setDiscardOpen(true) : reloadLatest())}
              >
                Reload latest
              </Button>
              {loaded ? (
                <Button size="sm" icon={<IconDownloadOutline16 />} onClick={download}>
                  Download draft
                </Button>
              ) : null}
            </>
          }
        >
          {error}
        </Alert>
      ) : null}
      {loaded && conflict && !error ? (
        <Alert
          tone="warning"
          actions={
            <Button size="sm" onClick={() => setDiscardOpen(true)}>
              Reload latest
            </Button>
          }
        >
          This document changed while you were away. Your unsaved draft is retained; download it
          before loading the latest version.
        </Alert>
      ) : null}
      {owner && intent ? (
        <DocumentSaveNotice
          text={markdown}
          returnFocus={titleInput}
          busy={busy}
          canRetry={canSave}
          error={error}
          onRetry={() => void save()}
        />
      ) : null}
      {loaded || !error ? (
        <div
          className="document-workspace__body document-page__body"
          data-comments={commentsOpen || undefined}
        >
          <div className="document-workspace__canvas document-page__canvas">
            {loaded ? (
              <Suspense
                fallback={
                  <div className="document-editor__paper">
                    <SkeletonRows rows={6} label="Opening editor" />
                  </div>
                }
              >
                <RichDocumentEditor
                  key={`${id}:${revision}`}
                  source={markdown}
                  editable={canChange}
                  onChange={setMarkdown}
                  onSave={() => void save()}
                />
              </Suspense>
            ) : (
              <div className="document-editor__paper">
                <SkeletonRows rows={6} label="Loading document" />
              </div>
            )}
          </div>
          {loaded && commentsPresence.present ? (
            <DocumentComments
              client={client}
              exiting={commentsPresence.exiting}
              document={loaded.document}
              viewer={viewer}
              shareToken={shareToken}
              onUpdated={updateMetadata}
              onClose={() => setCommentsOpen(false)}
            />
          ) : null}
        </div>
      ) : null}
      {loaded && owner ? (
        <DocumentSharing
          key={loaded.document.id}
          client={client}
          document={loaded.document}
          open={shareOpen}
          onUpdated={updateMetadata}
          onClose={() => setShareOpen(false)}
        />
      ) : null}
      {loaded ? (
        <Modal
          open={discardOpen}
          title="Load the latest document?"
          onClose={() => setDiscardOpen(false)}
          footer={
            <>
              <Button onClick={download}>Download draft</Button>
              <Button
                variant="danger"
                onClick={() => {
                  retainDocumentDraft(viewer, id);
                  setDiscardOpen(false);
                  setIntent(undefined);
                  reloadLatest();
                }}
              >
                Discard draft and reload
              </Button>
            </>
          }
        >
          <p>Your unsaved changes will be replaced by the latest saved version.</p>
        </Modal>
      ) : null}
    </section>
  );
}
