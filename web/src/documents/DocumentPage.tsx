import { AsyncStatus } from '../ui/AsyncStatus';
import { useEffect, useId, useRef, useState } from 'react';
import { DocumentError, type DocumentsClient, type DocumentView } from '../api/documents';
import { useDocumentDetail } from '../data/documents/query';
import {
  useDocumentCommand,
  useDocumentOperation,
  useDocumentRequest,
} from '../data/documents/requests';
import type { AppRoute } from '../routing/routes';
import { DocumentNavigationGuard } from './DocumentNavigationGuard';
import { Button } from '../ui/Button';
import { Alert } from '../ui/Alert';
import { DocumentCanvas } from './DocumentCanvas';
import { IconChevronLeftOutline14, IconShareOutline16, IconDownloadOutline16 } from '../ui/icons';
import { useFocusRecovery } from '../ui/focus/useFocusRecovery';
import { focusTarget } from '../ui/focus';
import { useDocumentTitle } from '../ui/useDocumentTitle';
import { DocumentComments } from './DocumentComments';
import { DocumentDiscardDialog } from './DocumentDiscardDialog';
import { DocumentTitle, documentTitleError } from './DocumentTitle';
import { useCommentsPanel } from './useCommentsPanel';
import { DocumentDeletion } from './DocumentDeletion';
import { DocumentSharing } from './DocumentSharing';
import { DocumentSaveButton, DocumentSaveNotice, DocumentSaveStatus } from './DocumentSaveNotice';
import { DocumentLimitNotice } from './DocumentLimitNotice';
import { downloadDocumentDraft } from './documentDownload';
import * as documentLimits from './documentLimits';
import { documentDraft, retainDocumentDraft, type DocumentSaveIntent } from './drafts';
import { useDocumentShareToken } from './shareToken';
import { ownsSavedDocument } from './savedExport';
import { savedDocumentExportEnabled } from './savedExportFeature';
import { useSavedDocumentExport } from './useSavedDocumentExport';
interface Loaded {
  readonly generation: string;
  readonly authority: string;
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
  const share = useDocumentShareToken(id, viewer);
  const shareToken = share?.token;
  const [loadedSnapshot, setLoaded] = useState<Loaded>();
  const [revoked, setRevoked] = useState(false);
  const [error, setError] = useState<string>();
  const [limit, setLimit] = useState<documentLimits.DocumentRefusal>();
  const [revision, setRevision] = useState(0);
  const [title, setTitle] = useState('');
  const [markdown, setMarkdown] = useState('');
  const [editorVersion, setEditorVersion] = useState(0);
  const detail = useDocumentDetail(
    client,
    id,
    viewer,
    shareToken,
    revision,
    share !== undefined && !revoked,
  );
  const editorRetained = !revoked && loadedSnapshot?.authority === detail.authority;
  const loaded =
    detail.enabled && loadedSnapshot?.generation === detail.generation ? loadedSnapshot : undefined;
  const pendingTitle = error ? 'Document unavailable' : 'Opening document';
  useDocumentTitle(loaded?.document.title ?? pendingTitle, 'task');
  const pageRoot = useRef<HTMLElement>(null);
  const backButton = useRef<HTMLButtonElement>(null);
  const { commentsOpen, commentsButton, panelRef, closeComments, toggleComments } =
    useCommentsPanel(pageRoot, backButton, loaded !== undefined);
  const [preview, setPreview] = useState(false);
  const [shareOpen, setShareOpen] = useState(false);
  const [discardOpen, setDiscardOpen] = useState(false);
  const [conflict, setConflict] = useState(false);
  const { isPending: busy, mutateAsync: perform } = useDocumentOperation();
  const [intent, setIntent] = useState<DocumentSaveIntent>();
  const mutation = useDocumentRequest(client, id, viewer);
  const runUpdate = useDocumentCommand<DocumentView>();
  const titleInput = useRef<HTMLInputElement>(null);
  const saveButton = useRef<HTMLButtonElement>(null);
  const reloadButton = useRef<HTMLButtonElement>(null);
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
      (dirty && !documentTitleError(title) && markdown.trim().length > 0 && !oversized));
  const revoke = () => {
    detail.cancel();
    setRevoked(true);
    mutation.cancel();
    cancelExport();
    retainDocumentDraft(viewer, id);
    setLoaded(undefined);
    setTitle('');
    setMarkdown('');
    setIntent(undefined);
    setLimit(undefined);
    setShareOpen(false);
    setDiscardOpen(false);
  };
  const { announcement, exporting, exportSaved, cancelExport } = useSavedDocumentExport({
    client,
    id,
    viewer,
    allowed: canExport && !busy && intent === undefined,
    onAccessLost: revoke,
    onError: setError,
  });
  const exportFocus = useFocusRecovery({
    rootRef: pageRoot,
    keys: ['export'],
    fallbackRef: error ? reloadButton : backButton,
    active: exportEnabled,
  });
  const saveFocus = useFocusRecovery({
    rootRef: pageRoot,
    keys: ['save'],
    fallbackRef: owner && !preview && !conflict ? titleInput : error ? reloadButton : backButton,
  });
  const { data: detailValue, error: detailError, generation: detailGeneration } = detail;
  const [lastRead, setLastRead] = useState({ detailValue, detailError, detailGeneration });
  if (
    lastRead.detailValue !== detailValue ||
    lastRead.detailError !== detailError ||
    lastRead.detailGeneration !== detailGeneration
  ) {
    setLastRead({ detailValue, detailError, detailGeneration });
    if (detailValue) {
      const { document, source } = detailValue;
      const retained = document.access === 'owner' ? documentDraft(viewer, id) : undefined;
      const nextMarkdown = retained?.markdown ?? source.markdown;
      if (nextMarkdown !== markdown) setEditorVersion((version) => version + 1);
      setLoaded({
        generation: detailGeneration,
        authority: detail.authority,
        document,
        markdown: source.markdown,
        baseSourceRevision: retained?.sourceRevision ?? document.source_revision,
      });
      setTitle(retained?.title ?? document.title);
      setMarkdown(nextMarkdown);
      setIntent(retained?.saveIntent);
      setLimit(retained?.limit);
      setConflict(
        retained !== undefined &&
          !retained.saveIntent &&
          retained.sourceRevision !== document.source_revision,
      );
      setError(undefined);
    } else if (detailError) {
      setLoaded(undefined);
      const status = detailError instanceof DocumentError ? detailError.status : undefined;
      setError(
        status !== undefined && [400, 403, 404, 410].includes(status)
          ? 'Check the link or ask the sender for access.'
          : 'Try again in a moment.',
      );
    }
  }
  useEffect(() => {
    if (detailValue && detailValue.document.access !== 'owner') retainDocumentDraft(viewer, id);
  }, [detailValue, id, viewer]);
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
    if (!loaded || !canSave) return;
    const request = mutation.begin();
    if (!request) return;
    const retained = intent ?? {
      key: crypto.randomUUID(),
      body: { title: title.trim(), markdown, expected_revision: loaded.document.revision },
    };
    const submittedTitle = intent ? retained.body.title : title;
    setIntent(retained);
    setError(undefined);
    setLimit(undefined);
    await perform(async () => {
      try {
        const document = await runUpdate(
          (options) => client.update(id, retained.body, options),
          request.signal,
          retained.key,
        );
        if (request.signal.aborted) return;
        if (
          saveButton.current &&
          saveButton.current.ownerDocument.activeElement === saveButton.current
        )
          focusTarget(titleInput.current, { preventScroll: true });
        setLoaded({
          generation: detailGeneration,
          authority: detail.authority,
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
        request.finish();
      }
    });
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
    setRevoked(false);
    setLoaded(undefined);
    setError(undefined);
    setRevision((value) => value + 1);
  };
  const download = () => downloadDocumentDraft(title, markdown);
  return (
    <section
      ref={pageRoot}
      tabIndex={-1}
      className="document-workspace document-page"
      aria-label="Document"
    >
      <DocumentNavigationGuard
        id={id}
        protectedChanges={Boolean(owner && (dirty || intent))}
        saving={intent !== undefined}
      />
      <header className="document-workspace__header document-page__header">
        <div className="document-page__heading">
          <Button
            ref={backButton}
            size="sm"
            variant="ghost"
            icon={<IconChevronLeftOutline14 />}
            aria-label="Back to artifacts"
            onClick={() => onNavigate({ kind: 'artifacts' })}
          />
          {loaded ? (
            <DocumentTitle
              ref={titleInput}
              title={title}
              owner={owner}
              editable={owner && !preview && !conflict}
              reading={preview}
              saving={busy}
              onChange={setTitle}
              onSave={save}
            />
          ) : (
            <h1 aria-busy={!error}>{pendingTitle}</h1>
          )}
        </div>
        {loaded ? (
          <p className="document-page__subtitle">
            Artifacts · {owner ? (preview ? 'You’re previewing' : 'You’re editing') : 'Read only'}
          </p>
        ) : null}
        {loaded ? (
          <div className="document-page__controls">
            <DocumentSaveStatus
              busy={busy}
              conflict={conflict}
              pending={intent !== undefined}
              dirty={dirty}
              preview={preview}
            />
            <div className="document-page__actions">
              {owner ? (
                <div className="document-workspace__mode" role="group" aria-label="Document mode">
                  <Button
                    variant="ghost"
                    size="sm"
                    aria-pressed={!preview}
                    onClick={() => setPreview(false)}
                  >
                    Edit
                  </Button>
                  <Button
                    variant="ghost"
                    size="sm"
                    aria-pressed={preview}
                    onClick={() => setPreview(true)}
                  >
                    Preview
                  </Button>
                </div>
              ) : null}
              <Button
                variant="outline"
                size="sm"
                ref={commentsButton}
                aria-expanded={commentsOpen}
                onClick={toggleComments}
              >
                Comments
              </Button>
              {owner ? (
                <Button
                  variant="outline"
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
                  variant="outline"
                  size="sm"
                  ref={exportFocus.itemRef('export')}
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
                <DocumentSaveButton
                  ref={saveButton}
                  unavailable={!canSave}
                  pending={!!intent}
                  onSave={save}
                />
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
        <AsyncStatus
          as="p"
          live="polite"
          className="sr-only"
          aria-label="Saved document export"
          aria-atomic="true"
        >
          {announcement}
        </AsyncStatus>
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
                variant="outline"
                size="sm"
                ref={reloadButton}
                onClick={() => (loaded && dirty ? setDiscardOpen(true) : reloadLatest())}
              >
                Reload latest
              </Button>
              {loaded ? (
                <Button
                  variant="outline"
                  size="sm"
                  icon={<IconDownloadOutline16 />}
                  onClick={download}
                >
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
            <Button variant="outline" size="sm" onClick={() => setDiscardOpen(true)}>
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
          ref={saveFocus.itemRef('save')}
          busy={busy}
          canRetry={canSave}
          error={error}
          onRetry={() => void save()}
        />
      ) : null}
      {editorRetained || !error ? (
        <div
          className="document-workspace__body document-page__body"
          data-comments={commentsOpen || undefined}
        >
          <DocumentCanvas
            mounted={editorRetained}
            visible={loaded !== undefined}
            version={editorVersion}
            markdown={markdown}
            editable={canChange}
            onChange={setMarkdown}
            onSave={() => void save()}
          />
          {loaded ? (
            <DocumentComments
              client={client}
              open={commentsOpen}
              document={loaded.document}
              viewer={viewer}
              shareToken={shareToken}
              onUpdated={updateMetadata}
              onClose={closeComments}
              panelRef={panelRef}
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
        <DocumentDiscardDialog
          open={discardOpen}
          onClose={() => setDiscardOpen(false)}
          onDownload={download}
          onDiscard={() => {
            retainDocumentDraft(viewer, id);
            setDiscardOpen(false);
            setIntent(undefined);
            reloadLatest();
          }}
        />
      ) : null}
    </section>
  );
}
