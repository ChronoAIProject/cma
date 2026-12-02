import { useCallback, useEffect, useRef, useState } from 'react';
import type { DocumentShareRecipient } from '@cma/client';
import {
  DocumentError,
  newDocumentShareToken,
  type DocumentsClient,
  type DocumentView,
  type DocumentPermission,
  type DocumentShare,
  type DocumentLink,
} from '../api/documents';
import type { CommandOptions } from '../api/client';
import { documentShareUrl } from './shareToken';
import { Modal } from '../ui/Modal';
import { Button } from '../ui/Button';
import { Alert } from '../ui/Alert';
import { Picker } from '../ui/Picker';
import { ShareRecipientSearch } from '../ui/ShareRecipientSearch';
import { useFocusRecovery } from '../ui/focus/useFocusRecovery';
import { DocumentShareLink, documentSharePermission } from './DocumentShareLink';

type Revocation = { kind: 'person' | 'link'; id: string };
type Intent = {
  key: string;
  action: (options: CommandOptions) => Promise<DocumentView>;
  revocation?: Revocation;
};
export function DocumentSharing({
  client,
  document,
  open,
  onUpdated,
  onClose,
}: {
  readonly client: DocumentsClient;
  readonly document: DocumentView;
  readonly open: boolean;
  readonly onUpdated: (document: DocumentView) => void;
  readonly onClose: () => void;
}) {
  const [shares, setShares] = useState<readonly DocumentShare[]>([]);
  const [links, setLinks] = useState<readonly DocumentLink[]>([]);
  const [urls, setUrls] = useState<ReadonlyMap<string, string>>(new Map());
  const [recipients, setRecipients] = useState<readonly DocumentShareRecipient[]>([]);
  const [recipient] = recipients;
  const search = useCallback(
    (query: string, signal: AbortSignal) => client.shareRecipients(document.id, query, { signal }),
    [client, document.id],
  );
  const [permission, setPermission] = useState<DocumentPermission>('read');
  const [error, setError] = useState<string>();
  const [notice, setNotice] = useState<string>();
  const [reload, setReload] = useState(0);
  const [busy, setBusy] = useState(false);
  const [inventoryReady, setInventoryReady] = useState(false);
  const [refreshTarget, setRefreshTarget] = useState<Revocation>();
  const [intent, setIntent] = useState<Intent>();
  const request = useRef<AbortController | undefined>(undefined);
  const sharingRoot = useRef<HTMLDivElement>(null);
  const createLinkButton = useRef<HTMLButtonElement>(null);
  const createdLink = useRef<string | undefined>(undefined);
  const linkFocus = useFocusRecovery({
    rootRef: sharingRoot,
    keys: links.map((link) => link.id),
    fallbackRef: createLinkButton,
    active: open,
  });
  const locked = busy || intent !== undefined || !inventoryReady;
  useEffect(() => () => request.current?.abort(), []);
  useEffect(() => {
    if (!open) return;
    const read = new AbortController();
    void Promise.all([
      client.shares(document.id, { signal: read.signal }),
      client.links(document.id, { signal: read.signal }),
    ]).then(
      ([users, values]) => {
        if (!read.signal.aborted) {
          setShares(users);
          setLinks(values);
          setInventoryReady(true);
        }
      },
      (cause) => {
        if (!read.signal.aborted)
          setError(cause instanceof Error ? cause.message : 'Sharing could not be loaded.');
      },
    );
    return () => read.abort();
  }, [client, document.id, open, reload]);
  useEffect(() => {
    if (!notice) return;
    const timer = setTimeout(() => setNotice(undefined), 3000);
    return () => clearTimeout(timer);
  }, [notice]);
  const readAccess = async (signal: AbortSignal, target?: Revocation) => {
    const next = await client.read(document.id, { signal });
    if (next.id !== document.id || next.access !== 'owner')
      throw new Error('Access could not be confirmed.');
    const [users, values] = await Promise.all([
      client.shares(document.id, { signal }),
      client.links(document.id, { signal }),
    ]);
    const confirmed = await client.read(document.id, { signal });
    if (
      confirmed.id !== next.id ||
      confirmed.access !== 'owner' ||
      confirmed.revision !== next.revision
    )
      throw new Error('Access changed while refreshing. Try again.');
    if (signal.aborted) return;
    onUpdated(confirmed);
    setShares(users);
    setLinks(values);
    setInventoryReady(true);
    setRefreshTarget(undefined);
    const present =
      target?.kind === 'person'
        ? users.some((share) => share.subject === target.id)
        : values.some((link) => link.id === target?.id);
    setNotice(target && !present ? 'This share is no longer active.' : 'Access refreshed.');
  };
  const run = async (action?: Intent['action'], revocation?: Revocation) => {
    if (request.current || document.access !== 'owner' || (!intent && !inventoryReady)) return;
    const retained =
      intent ?? (action ? { key: crypto.randomUUID(), action, revocation } : undefined);
    if (!retained) return;
    const mutation = new AbortController();
    request.current = mutation;
    setIntent(retained);
    setBusy(true);
    setError(undefined);
    setNotice(undefined);
    try {
      const next = await retained.action({ signal: mutation.signal, idempotencyKey: retained.key });
      if (mutation.signal.aborted) return;
      onUpdated(next);
      setIntent(undefined);
      setInventoryReady(false);
      setReload((value) => value + 1);
      setNotice('Sharing updated.');
    } catch (cause) {
      if (!mutation.signal.aborted) {
        if (cause instanceof DocumentError && cause.status >= 400 && cause.status < 500) {
          setIntent(undefined);
          if (retained.revocation && [404, 409].includes(cause.status)) {
            setInventoryReady(false);
            setRefreshTarget(retained.revocation);
            try {
              await readAccess(mutation.signal, retained.revocation);
            } catch {
              if (!mutation.signal.aborted)
                setError('Sharing could not be confirmed. Refresh access to check the grant.');
            }
            return;
          }
        }
        if (retained.revocation) {
          setError('Revocation has not been confirmed. The last confirmed access is shown.');
        } else if (cause instanceof DocumentError && cause.code === 'share_recipient_unavailable') {
          setError('This recipient is unavailable. Search for an eligible CMA user.');
        } else {
          setError(
            cause instanceof Error
              ? cause.message
              : 'Sharing could not be confirmed. Retry the same change.',
          );
        }
      }
    } finally {
      request.current = undefined;
      if (!mutation.signal.aborted) setBusy(false);
    }
  };
  const close = () => {
    createdLink.current = undefined;
    setInventoryReady(false);
    onClose();
  };
  const refresh = async () => {
    if (request.current) return;
    const read = new AbortController();
    request.current = read;
    setBusy(true);
    setInventoryReady(false);
    setNotice(undefined);
    try {
      await readAccess(read.signal, refreshTarget);
      if (!read.signal.aborted) setError(undefined);
    } catch (cause) {
      if (!read.signal.aborted)
        setError(cause instanceof Error ? cause.message : 'Sharing could not be refreshed.');
    } finally {
      request.current = undefined;
      if (!read.signal.aborted) setBusy(false);
    }
  };
  const createLink = () => {
    if (locked || request.current) return;
    const token = newDocumentShareToken();
    void run(async (options) => {
      const value = await client.createLink(
        document.id,
        { expected_revision: document.revision, permission, token },
        options,
      );
      const linkId = value.link?.id;
      if (linkId && !options.signal?.aborted) {
        createdLink.current = linkId;
        setUrls((old) => new Map(old).set(linkId, documentShareUrl(document.id, token)));
      }
      return value.document;
    });
  };
  const focusNewCopyButton = (id: string, button: HTMLButtonElement | null) => {
    if (!button || createdLink.current !== id) return;
    createdLink.current = undefined;
    // Respect navigation inside the dialog while the link list refreshes.
    if (button.ownerDocument.activeElement === createLinkButton.current) button.focus();
  };
  return (
    <Modal
      open={open}
      title={`Share ${document.title}`}
      dismissible={!busy}
      recoverFocusOnContentChange
      onClose={close}
      footer={
        <Button onClick={close} disabled={busy}>
          Done
        </Button>
      }
    >
      <div className="document-sharing" ref={sharingRoot} tabIndex={-1}>
        <p>Share this document with a person or create a link. Only you can edit its contents.</p>
        <Picker
          label="Recipient permission"
          options={[
            { value: 'read', label: documentSharePermission.label('read') },
            { value: 'comment', label: documentSharePermission.label('comment') },
          ]}
          value={permission}
          disabled={locked}
          onChange={(value) => setPermission(value as DocumentPermission)}
        />
        <form
          className="document-sharing__add"
          onSubmit={(event) => {
            event.preventDefault();
            if (recipient)
              void run(async (options) => {
                const next = await client.grant(
                  document.id,
                  recipient.subject,
                  { expected_revision: document.revision, permission },
                  options,
                );
                if (!options.signal?.aborted) setRecipients([]);
                return next;
              });
          }}
        >
          <ShareRecipientSearch
            search={search}
            value={recipients}
            onChange={setRecipients}
            disabled={locked}
            single
          />
          <Button type="submit" disabled={locked || !recipient}>
            Add person
          </Button>
        </form>
        <ul className="document-sharing__list" aria-label="People with access">
          {shares.map((share) => (
            <li key={share.subject}>
              <span title={share.subject}>{share.subject}</span>
              <small>{documentSharePermission.fromWire(share.permission)}</small>
              <Button
                size="sm"
                disabled={locked}
                onClick={() =>
                  void run(
                    (options) =>
                      client.revoke(document.id, share.subject, document.revision, options),
                    { kind: 'person', id: share.subject },
                  )
                }
              >
                Remove
              </Button>
            </li>
          ))}
        </ul>
        <section>
          <h2>Share links</h2>
          <Button ref={createLinkButton} aria-disabled={locked || undefined} onClick={createLink}>
            Create {permission === 'comment' ? 'comment' : 'view'} link
          </Button>
          <ul className="document-sharing__list" aria-label="Active share links">
            {links.map((link) => (
              <DocumentShareLink
                key={link.id}
                link={link}
                url={urls.get(link.id)}
                locked={locked}
                rowRef={linkFocus.itemRef(link.id)}
                copyRef={(button) => focusNewCopyButton(link.id, button)}
                onCopied={setNotice}
                onCopyError={setError}
                onRevoke={() => {
                  if (locked) return;
                  void run(
                    (options) =>
                      client.revokeLink(document.id, link.id, document.revision, options),
                    { kind: 'link', id: link.id },
                  );
                }}
              />
            ))}
          </ul>
        </section>
        {!inventoryReady && !error ? <p role="status">Refreshing access…</p> : null}
        {notice ? <p role="status">{notice}</p> : null}
        {error ? (
          <Alert
            tone="error"
            actions={
              intent ? (
                <Button disabled={busy} onClick={() => void run()}>
                  Retry change
                </Button>
              ) : (
                <Button disabled={busy} onClick={() => void refresh()}>
                  Refresh access
                </Button>
              )
            }
          >
            {error}
          </Alert>
        ) : null}
      </div>
    </Modal>
  );
}
