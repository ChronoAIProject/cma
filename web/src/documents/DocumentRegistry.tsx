import { AsyncStatus } from '../ui/AsyncStatus';
import { useCmaClient } from '../api/context';
import { checkCreateAccount } from '../auth/createAccount';
import { useDocumentQuery, useDocumentSearch } from '../data/documents/query';
import {
  useDocumentCommand,
  useDocumentOperation,
  useDocumentRequest,
} from '../data/documents/requests';
import { DocsLink } from '../services/DocsLink';
import { CreationRequestHelp } from './CreationRequestHelp';
import { DocumentLimitNotice } from './DocumentLimitNotice';
import { DocumentGallery } from './DocumentGallery';
import { DocumentDeleteDialog } from './DocumentDeleteDialog';
import { DocumentQuota, useDocumentQuota } from './DocumentQuota';
import { documentLimit, documentWriteRefused } from './documentLimits';
import { downloadDocumentFile } from './documentDownload';
import {
  blankDocumentMarkdown,
  readCreationRecovery,
  writeCreationRecovery,
  type CreationRecovery,
} from './creationRecovery';
import { useFocusRecovery } from '../ui/focus/useFocusRecovery';
import { useCallback, useEffect, useRef, useState } from 'react';
import { DocumentError, type DocumentsClient, type DocumentView } from '../api/documents';
import type { AppRoute } from '../routing/routes';
import { Alert } from '../ui/Alert';
import { Button } from '../ui/Button';
import { Input } from '../ui/Input';
import { Modal } from '../ui/Modal';
import { PageHeader } from '../ui/PageHeader';
import { SkeletonRows } from '../ui/Skeleton';
import { IconPlusOutline16, IconListPenOutline16 } from '../ui/icons';
import { emptyState, searchStatusMessage } from './documentRegistryMessages';
import { replaceLibraryFilters, useLibraryFilters } from './libraryHistory';
export function DocumentRegistry({
  client,
  viewer,
  canCreate,
  onNavigate,
}: {
  readonly client: DocumentsClient;
  readonly viewer: string;
  readonly canCreate: boolean;
  readonly onNavigate: (route: AppRoute) => void;
}) {
  const { readCreateAccount } = useCmaClient();
  const { scope, query } = useLibraryFilters(viewer);
  const normalizedQuery = query.trim();
  const [cursor, setCursor] = useState<string>();
  const [next, setNext] = useState<string | null>(null);
  const [retainedItems, setItems] = useState<readonly DocumentView[]>([]);
  const [loading, setLoading] = useState(true);
  const [error, setError] = useState<string>();
  const [reload, setReload] = useState(0);
  const [quotaRevision, setQuotaRevision] = useState(0);
  const [deleting, setDeleting] = useState<DocumentView>();
  const [deletedDocumentId, setDeletedDocumentId] = useState<string>();
  const searchInput = useRef<HTMLInputElement>(null);
  const focusRoot = useRef<HTMLElement>(null);
  const { itemRef } = useFocusRecovery({
    rootRef: focusRoot,
    keys: ['retry', 'clear'],
    fallbackRef: searchInput,
  });
  const deleted = useRef(false);
  const returnAfterDelete = useCallback(() => (deleted.current ? searchInput.current : null), []);
  const quota = useDocumentQuota(client, deletedDocumentId, quotaRevision, viewer);
  const refreshQuota = () => setQuotaRevision((value) => value + 1);
  const [create, setCreate] = useState(false);
  const [saved, setSaved] = useState(() => readCreationRecovery(viewer));
  const [title, setTitle] = useState(saved.recovery?.request.title ?? 'Untitled');
  const { isPending: busy, mutateAsync: perform } = useDocumentOperation();
  const [createError, setCreateError] = useState<string>();
  const { recovery, error: recoveryError } = saved;
  const intent = recovery?.request;
  const refused = documentWriteRefused(recovery?.status);
  const mutation = useDocumentRequest(client, viewer);
  const runCreate = useDocumentCommand<DocumentView>();
  const resetList = () => {
    setCursor(undefined);
    setNext(null);
    setItems([]);
    setLoading(true);
    setError(undefined);
  };
  const settledQuery = useDocumentSearch(normalizedQuery);
  const list = useDocumentQuery(
    client,
    ['list', scope, normalizedQuery, cursor, reload],
    normalizedQuery === settledQuery
      ? (signal) => client.list({ scope, q: normalizedQuery || undefined, cursor, signal })
      : undefined,
    viewer,
  );
  const listIdentity = JSON.stringify([list.generation, scope, normalizedQuery]);
  const [previousList, setPreviousList] = useState(listIdentity);
  if (previousList !== listIdentity) {
    setPreviousList(listIdentity);
    resetList();
  }
  const items = list.enabled && previousList === listIdentity ? retainedItems : [];
  const { data: page, error: listError, pending: listPending } = list;
  const [lastRead, setLastRead] = useState({ cursor, listError, listPending, page });
  if (
    lastRead.cursor !== cursor ||
    lastRead.listError !== listError ||
    lastRead.listPending !== listPending ||
    lastRead.page !== page
  ) {
    setLastRead({ cursor, listError, listPending, page });
    setLoading(listPending);
    if (page) {
      setItems((previous) =>
        cursor
          ? [...new Map([...previous, ...page.items].map((item) => [item.id, item])).values()]
          : page.items,
      );
      setNext(page.next);
      setError(undefined);
    } else if (listError) {
      const status = listError instanceof DocumentError ? listError.status : undefined;
      if (status !== undefined && [401, 403, 404].includes(status)) {
        setItems([]);
        setNext(null);
      }
      setError('Couldn’t load Artifacts. Check your connection and try again.');
    }
  }
  useEffect(() => {
    if (listError)
      console.warn('Artifact list read failed.', {
        status: listError instanceof DocumentError ? listError.status : undefined,
      });
  }, [listError]);
  const openDocument = (documentId: string) => onNavigate({ kind: 'document', documentId });
  const createDocument = async () => {
    if (
      mutation.pending() ||
      !canCreate ||
      recoveryError ||
      !title.trim() ||
      new TextEncoder().encode(title.trim()).length > 240
    )
      return;
    const retained = intent ?? {
      title: title.trim(),
      markdown: blankDocumentMarkdown,
      key: crypto.randomUUID(),
      startedAt: new Date().toISOString(),
    };
    const savedBeforeDispatch: CreationRecovery = recovery ?? {
      request: retained,
      uncertain: false,
      unsent: true,
    };
    const request = mutation.begin();
    if (!request) return;
    const storageError = recovery ? undefined : writeCreationRecovery(viewer, savedBeforeDispatch);
    if (storageError) {
      request.finish();
      setSaved({ recovery, error: storageError });
      return;
    }
    setSaved({ recovery: savedBeforeDispatch });
    setCreateError(undefined);
    await perform(async () => {
      const pending = { request: retained, uncertain: true };
      let dispatched = false;
      try {
        const document = await runCreate(
          async (options) => {
            await checkCreateAccount(readCreateAccount, viewer, options.signal);
            options.signal?.throwIfAborted();
            const latest = readCreationRecovery(viewer);
            if (latest.recovery?.request.key !== retained.key) {
              const error =
                latest.error ?? 'This creation request changed. Reopen Artifacts to continue.';
              setSaved({ recovery: latest.recovery, error });
              throw new Error(error);
            }
            const storageError = writeCreationRecovery(viewer, pending);
            if (storageError) {
              setSaved({ recovery: savedBeforeDispatch, error: storageError });
              throw new Error(storageError);
            }
            dispatched = true;
            setSaved({ recovery: pending });
            return client.create({ title: retained.title, markdown: retained.markdown }, options);
          },
          request.signal,
          retained.key,
        );
        if (!request.signal.aborted) {
          const storageError = writeCreationRecovery(viewer);
          if (storageError) {
            setSaved({ recovery: pending, error: storageError });
            return;
          }
          setSaved({});
          openDocument(document.id);
        }
      } catch (cause) {
        if (!request.signal.aborted) {
          if (!dispatched) {
            if (cause instanceof Error && cause.name !== 'AbortError')
              setCreateError(cause.message);
            return;
          }
          const status = cause instanceof DocumentError ? cause.status : undefined;
          const failed = {
            request: retained,
            uncertain: !!recovery?.uncertain || !documentWriteRefused(status) || status === 409,
            status,
            limit: documentLimit(cause),
            limitReasons: cause instanceof DocumentError ? cause.limitReasons : undefined,
          };
          const storageError = writeCreationRecovery(viewer, failed);
          setSaved({
            recovery: storageError ? pending : failed,
            error: storageError,
          });
          if (failed.limit) {
            refreshQuota();
            console.warn('Document creation refused by a limit.', { limit: failed.limit });
          } else
            setCreateError(
              cause instanceof Error ? cause.message : 'No confirmation was received.',
            );
        }
      } finally {
        request.finish();
      }
    });
  };
  const empty = emptyState(scope, normalizedQuery);
  const searchStatus =
    normalizedQuery && !loading && !error ? searchStatusMessage(items.length, next !== null) : '';
  return (
    <section ref={focusRoot} tabIndex={-1} className="documents-page" aria-label="Artifacts">
      <PageHeader
        placement="documents-page__header"
        title="Artifacts"
        description={<DocsLink view="find-your-outputs">Help finding your outputs</DocsLink>}
        actions={
          (canCreate && !recoveryError) || intent ? (
            <Button variant="primary" icon={<IconPlusOutline16 />} onClick={() => setCreate(true)}>
              {intent ? 'Resume creation' : 'New document'}
            </Button>
          ) : null
        }
      />
      <DocumentQuota
        {...quota}
        waitingForDeletion={deletedDocumentId !== undefined}
        onRefresh={refreshQuota}
      />
      {recoveryError && !create ? <Alert tone="error">{recoveryError}</Alert> : null}
      {intent && !create ? (
        <Alert tone="warning" title={`Creation request: ${intent.title}`}>
          {recovery?.unsent
            ? 'This request hasn’t been sent.'
            : refused
              ? 'The last attempt was refused.'
              : 'Creation has not been confirmed.'}{' '}
          Choose Resume creation to return to this request.
        </Alert>
      ) : null}
      <div className="documents-page__filters">
        <div className="documents-page__tabs" role="group" aria-label="Artifact ownership">
          {(['all', 'owned', 'shared'] as const).map((value) => (
            <button
              key={value}
              type="button"
              aria-pressed={scope === value}
              onClick={() =>
                scope !== value && replaceLibraryFilters(viewer, { scope: value, query })
              }
            >
              {{ all: 'All', owned: 'Yours', shared: 'Shared with you' }[value]}
            </button>
          ))}
        </div>
        <Input
          ref={searchInput}
          aria-label="Search artifacts"
          placeholder="Search artifacts"
          type="search"
          value={query}
          maxLength={160}
          onChange={(event) => replaceLibraryFilters(viewer, { scope, query: event.target.value })}
        />
      </div>
      {canCreate && !intent && !recoveryError ? (
        <section className="documents-page__create" aria-label="Make something new">
          <p>Make something new</p>
          <button type="button" className="document-template" onClick={() => setCreate(true)}>
            <span>
              <IconListPenOutline16 size={32} />
            </span>
            <span className="document-template__label">
              <strong>Blank document</strong>
              <small>A fresh space for your ideas</small>
            </span>
          </button>
        </section>
      ) : null}
      <h2 className="documents-page__section-title">
        {normalizedQuery
          ? 'Search results'
          : scope === 'shared'
            ? 'Shared documents'
            : 'Your library'}
      </h2>
      <AsyncStatus as="p" live="polite" className="sr-only" aria-atomic="true">
        {searchStatus}
      </AsyncStatus>
      {error ? (
        <Alert
          tone="error"
          actions={
            <Button
              variant="outline"
              size="sm"
              ref={itemRef('retry')}
              onClick={() => {
                setError(undefined);
                setLoading(true);
                setReload((value) => value + 1);
              }}
            >
              Retry
            </Button>
          }
        >
          {error}
        </Alert>
      ) : null}
      <DocumentGallery
        items={items}
        loading={loading}
        viewer={viewer}
        deletionAvailable={quota.snapshot?.state === 'ready' && quota.snapshot.deletion_available}
        onOpen={openDocument}
        onDelete={(document) => {
          deleted.current = false;
          setDeleting(document);
        }}
      />
      {loading ? (
        <SkeletonRows label="Loading artifacts" />
      ) : items.length === 0 && !error ? (
        <div className="documents-page__empty">
          <IconListPenOutline16 size={24} />
          <strong>{empty.title}</strong>
          <p>{empty.description}</p>
          {normalizedQuery ? (
            <Button
              variant="outline"
              size="sm"
              ref={itemRef('clear')}
              onClick={() => replaceLibraryFilters(viewer, { scope, query: '' })}
            >
              Clear search
            </Button>
          ) : null}
        </div>
      ) : null}
      {next ? (
        <div className="documents-page__more">
          <Button variant="outline" size="sm" disabled={loading} onClick={() => setCursor(next)}>
            Load more
          </Button>
        </div>
      ) : null}
      {deleting ? (
        <DocumentDeleteDialog
          client={client}
          document={deleting}
          getReturnFocus={returnAfterDelete}
          onClose={() => setDeleting(undefined)}
          onDeleted={(id) => {
            deleted.current = true;
            setDeleting(undefined);
            setDeletedDocumentId(id);
            resetList();
            setReload((value) => value + 1);
          }}
        />
      ) : null}
      <Modal
        open={create}
        title="New document"
        dismissible={!busy}
        onClose={() => setCreate(false)}
        footer={
          <>
            <Button variant="outline" disabled={busy} onClick={() => setCreate(false)}>
              Cancel
            </Button>
            <Button
              variant="primary"
              aria-disabled={busy}
              disabled={
                !canCreate ||
                !!recoveryError ||
                !title.trim() ||
                new TextEncoder().encode(title.trim()).length > 240
              }
              onClick={() => void createDocument()}
            >
              {busy ? 'Creating…' : intent ? 'Retry creation' : 'Create document'}
            </Button>
          </>
        }
      >
        <div className="document-creation-fields">
          <label className="document-field">
            Title
            <Input
              value={title}
              maxLength={240}
              disabled={busy || intent !== undefined}
              data-initial-focus="true"
              aria-describedby={intent ? 'creation-title-help' : undefined}
              onFocus={(event) => {
                if (event.currentTarget.value === 'Untitled') event.currentTarget.select();
              }}
              onChange={(event) => setTitle(event.target.value)}
            />
          </label>
          {intent ? <p id="creation-title-help">The title stays with this request.</p> : null}
          {recoveryError ? <Alert tone="error">{recoveryError}</Alert> : null}
          {busy ? (
            <Alert tone="info">
              {recovery?.unsent
                ? 'Checking your signed-in account.'
                : 'Sending this creation request. Waiting for confirmation.'}
            </Alert>
          ) : null}
          {new TextEncoder().encode(title.trim()).length > 240 ? (
            <Alert tone="warning">Keep the title within 240 bytes.</Alert>
          ) : null}
          {intent && !busy ? (
            <>
              {recovery?.unsent ? (
                <Alert tone={createError ? 'error' : 'info'}>
                  {createError ?? 'This request hasn’t been sent.'}
                </Alert>
              ) : recovery?.limit ? (
                <DocumentLimitNotice
                  creating
                  limit={recovery.limit}
                  reasons={recovery.limitReasons}
                  onDownload={() =>
                    downloadDocumentFile({
                      blob: new Blob([intent.title], { type: 'text/plain;charset=utf-8' }),
                      filename: 'document-title.txt',
                    })
                  }
                >
                  {createError ? <p>{createError}</p> : null}
                  <p>Retry uses the same creation request.</p>
                  {recovery.uncertain ? <p>The original creation is still unconfirmed.</p> : null}
                </DocumentLimitNotice>
              ) : (
                <Alert
                  tone="error"
                  title={refused ? 'Creation request refused' : 'Creation not confirmed'}
                >
                  {createError ? <p>{createError}</p> : null}
                  {refused ? (
                    <p>
                      This attempt was refused (HTTP {recovery?.status}). Retry uses the same
                      request.
                    </p>
                  ) : (
                    <p>Creation has not been confirmed. Retry uses the same request.</p>
                  )}
                  {refused && recovery?.uncertain ? (
                    <p>The original creation is still unconfirmed.</p>
                  ) : null}
                </Alert>
              )}
              <p>You can return to Artifacts in this browser tab to resume this request.</p>
              {refused && !recovery?.uncertain && !recoveryError ? (
                <div className="document-creation-fields__actions">
                  <Button
                    variant="outline"
                    size="sm"
                    onClick={() => {
                      const storageError = writeCreationRecovery(viewer);
                      if (storageError) {
                        setSaved({ recovery, error: storageError });
                        return;
                      }
                      setSaved({});
                      setCreateError(undefined);
                    }}
                  >
                    Edit as a new request
                  </Button>
                </div>
              ) : null}
              <CreationRequestHelp request={intent} status={recovery?.status} refused={refused} />
            </>
          ) : null}
        </div>
      </Modal>
    </section>
  );
}
