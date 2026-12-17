import { AsyncStatus } from '../ui/AsyncStatus';
import { useCallback, useEffect, useLayoutEffect, useRef, useState } from 'react';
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
import styles from './DocumentSharing.module.css';
import { Button } from '../ui/Button';
import { Input } from '../ui/Input';
import { Alert } from '../ui/Alert';
import { Picker } from '../ui/Picker';
import { ShareRecipientSearch } from '../ui/ShareRecipientSearch';
import { recoverFocus } from '../ui/plate';

import { useDocumentQuery } from '../data/documents/query';
import {
  useDocumentCommand,
  useDocumentOperation,
  useDocumentRequest,
} from '../data/documents/requests';

type Revocation = { kind: 'person' | 'link'; id: string };
type LinkFocus = {
  readonly origin: HTMLButtonElement;
  readonly createdId?: string;
  readonly revokedId?: string;
};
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
  const [retainedShares, setShares] = useState<readonly DocumentShare[]>([]);
  const [retainedLinks, setLinks] = useState<readonly DocumentLink[]>([]);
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
  const { isPending: busy, mutateAsync: perform } = useDocumentOperation();
  const [inventoryReady, setInventoryReady] = useState(false);
  const [linkFocus, setLinkFocus] = useState<LinkFocus>();
  const completedLinkFocus = useRef<LinkFocus>(undefined);
  const createLinkButton = useRef<HTMLButtonElement>(null);
  const linksList = useRef<HTMLUListElement>(null);
  const [refreshTarget, setRefreshTarget] = useState<Revocation>();
  const [intent, setIntent] = useState<Intent>();
  const request = useDocumentRequest(client, document.id);
  const runShare = useDocumentCommand<DocumentView>();
  const inventory = useDocumentQuery(
    client,
    ['sharing', document.id, reload],
    open && document.access === 'owner'
      ? (signal) =>
          Promise.all([
            client.shares(document.id, { signal }),
            client.links(document.id, { signal }),
          ])
      : undefined,
  );
  const { data: access, error: accessError, enabled } = inventory;
  const shares = enabled ? retainedShares : [];
  const links = enabled ? retainedLinks : [];
  const locked = busy || intent !== undefined || !inventoryReady || !enabled;
  useLayoutEffect(() => {
    if (!open || locked || !linkFocus || completedLinkFocus.current === linkFocus) return;
    completedLinkFocus.current = linkFocus;
    const { origin, createdId, revokedId } = linkFocus;
    const active = origin.ownerDocument.activeElement;
    if (active !== origin && (origin.isConnected || active !== origin.ownerDocument.body)) return;
    if (createdId) {
      const copy = linksList.current?.querySelector<HTMLButtonElement>(
        `[data-copy-link="${CSS.escape(createdId)}"]`,
      );
      recoverFocus(copy, { preventScroll: true });
    } else if (revokedId && !retainedLinks.some((link) => link.id === revokedId)) {
      const remaining = linksList.current?.querySelector<HTMLButtonElement>('[data-revoke-link]');
      recoverFocus(remaining ?? createLinkButton.current, { preventScroll: true });
    }
  }, [open, locked, linkFocus, retainedLinks]);
  const [lastRead, setLastRead] = useState({ access, accessError });
  if (lastRead.access !== access || lastRead.accessError !== accessError) {
    setLastRead({ access, accessError });
    if (access) {
      setShares(access[0]);
      setLinks(access[1]);
      setInventoryReady(true);
    } else if (accessError) {
      setInventoryReady(false);
      setError(accessError instanceof Error ? accessError.message : 'Sharing could not be loaded.');
    }
  }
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
  const run = async (action?: Intent['action'], revocation?: Revocation, focus?: LinkFocus) => {
    if (
      request.pending() ||
      !enabled ||
      document.access !== 'owner' ||
      (!intent && !inventoryReady)
    )
      return;
    const retained =
      intent ?? (action ? { key: crypto.randomUUID(), action, revocation } : undefined);
    if (!retained) return;
    const mutation = request.begin();
    if (!mutation) return;
    setLinkFocus(focus);
    setIntent(retained);
    setError(undefined);
    setNotice(undefined);
    await perform(async () => {
      try {
        const next = await runShare(retained.action, mutation.signal, retained.key);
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
                if (!mutation.signal.aborted) {
                  setLinkFocus(undefined);
                  setError('Sharing could not be confirmed. Refresh access to check the grant.');
                }
              }
              return;
            }
          }
          setLinkFocus(undefined);
          if (retained.revocation) {
            setError('Revocation has not been confirmed. The last confirmed access is shown.');
          } else if (
            cause instanceof DocumentError &&
            cause.code === 'share_recipient_unavailable'
          ) {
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
        mutation.finish();
      }
    });
  };
  const close = () => {
    setLinkFocus(undefined);
    setReload((value) => value + 1);
    setInventoryReady(false);
    onClose();
  };
  const refresh = async () => {
    const read = request.begin();
    if (!read) return;
    setInventoryReady(false);
    setNotice(undefined);
    await perform(async () => {
      try {
        await readAccess(read.signal, refreshTarget);
        if (!read.signal.aborted) setError(undefined);
      } catch (cause) {
        if (!read.signal.aborted)
          setError(cause instanceof Error ? cause.message : 'Sharing could not be refreshed.');
      } finally {
        read.finish();
      }
    });
  };
  const createLink = (origin: HTMLButtonElement) => {
    if (locked) return;
    const token = newDocumentShareToken();
    const focus = origin.ownerDocument.activeElement === origin ? { origin } : undefined;
    void run(
      async (options) => {
        const value = await client.createLink(
          document.id,
          { expected_revision: document.revision, permission, token },
          options,
        );
        if (value.link && !options.signal?.aborted) {
          setUrls((old) => new Map(old).set(value.link!.id, documentShareUrl(document.id, token)));
          if (focus) setLinkFocus({ ...focus, createdId: value.link.id });
        }
        return value.document;
      },
      undefined,
      focus,
    );
  };
  return (
    <Modal
      open={open}
      title={`Share ${document.title}`}
      placement={styles.dialogPlacement}
      bodyPlacement={styles.bodyPlacement}
      dismissible={!busy}
      recoverFocusOnContentChange
      onClose={close}
      footer={
        <Button variant="outline" onClick={close} disabled={busy}>
          Done
        </Button>
      }
    >
      <div className="document-sharing">
        <p>Share this document with a person or create a link. Only you can edit its contents.</p>
        <Picker
          label="Recipient permission"
          options={[
            { value: 'read', label: 'Can view' },
            { value: 'comment', label: 'Can comment' },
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
          <Button variant="outline" size="sm" type="submit" disabled={locked || !recipient}>
            Add person
          </Button>
        </form>
        <ul className="document-sharing__list" aria-label="People with access">
          {shares.map((share) => (
            <li key={share.subject}>
              <span title={share.subject}>{share.display_name?.trim() || share.subject}</span>
              <small>{share.permission === 'comment' ? 'Can comment' : 'Can view'}</small>
              <Button
                variant="danger"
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
          <div className="document-sharing__section-header">
            <h2>Share links</h2>
            <Button
              ref={createLinkButton}
              variant="outline"
              size="sm"
              disabled={locked && !(linkFocus && !linkFocus.revokedId)}
              aria-disabled={locked}
              onClick={(event) => createLink(event.currentTarget)}
            >
              Create {permission === 'comment' ? 'comment' : 'view'} link
            </Button>
          </div>
          <ul ref={linksList} className="document-sharing__list" aria-label="Active share links">
            {links.map((link) => (
              <li key={link.id} className="document-sharing__link">
                <span>
                  {link.permission === 'comment' ? 'Can comment' : 'Can view'} ·{' '}
                  {new Date(link.created_at).toLocaleDateString()}
                </span>
                {urls.has(link.id) ? (
                  <>
                    <Input readOnly aria-label="Document share link" value={urls.get(link.id)} />
                    <Button
                      variant="outline"
                      size="sm"
                      data-copy-link={link.id}
                      onClick={() =>
                        void navigator.clipboard.writeText(urls.get(link.id)!).then(
                          () => setNotice('Link copied.'),
                          () =>
                            setError(
                              'Copy the link from the field. Clipboard access is unavailable.',
                            ),
                        )
                      }
                    >
                      Copy link
                    </Button>
                  </>
                ) : (
                  <small>The original link is available only when created.</small>
                )}
                <Button
                  variant="danger"
                  size="sm"
                  data-revoke-link={link.id}
                  disabled={locked && linkFocus?.revokedId !== link.id}
                  aria-disabled={locked}
                  onClick={(event) => {
                    if (locked) return;
                    const origin = event.currentTarget;
                    void run(
                      (options) =>
                        client.revokeLink(document.id, link.id, document.revision, options),
                      { kind: 'link', id: link.id },
                      origin.ownerDocument.activeElement === origin
                        ? { origin, revokedId: link.id }
                        : undefined,
                    );
                  }}
                >
                  Revoke
                </Button>
              </li>
            ))}
          </ul>
        </section>
        {!inventoryReady && !error ? (
          <AsyncStatus as="p" live="polite">
            Refreshing access…
          </AsyncStatus>
        ) : null}
        {notice ? (
          <AsyncStatus as="p" live="polite">
            {notice}
          </AsyncStatus>
        ) : null}
        {error ? (
          <Alert
            tone="error"
            actions={
              intent ? (
                <Button variant="outline" size="sm" disabled={busy} onClick={() => void run()}>
                  Retry change
                </Button>
              ) : (
                <Button variant="outline" size="sm" disabled={busy} onClick={() => void refresh()}>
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
