import { useEffect, useLayoutEffect, useRef, useState } from 'react';
import { ApiError, TransportError } from '@cma/client';
import { useAgentDetailRequest } from '../data/agentDetails/request';
import { useSessionMutation } from '../data/command';
import { fileBase64 } from '../api/agentFiles';
import { AsyncStatus } from '../ui/AsyncStatus';
import { focusTarget } from '../ui/focus';
import { Modal } from '../ui/Modal';
import { imageType, textContent } from './files/FilePreview';
import { ImagePreview } from './files/ImagePreview';
import { MessageContent } from './MessageContent';
import type { DeliverableSelection } from './previewSelection';
import { previewFormat, usePreviewRead, type PreviewValue } from './previewRead';
import { downloadFailureStatus, statusText } from './AnswerDeliverables';
import { saveDelivery } from './saveDelivery';
import {
  HtmlPreview,
  HtmlPreviewHeader,
  HtmlPreviewMessage,
  htmlPreviewEnabled,
} from '../preview/HtmlPreview';
import styles from './DeliverablePreview.module.css';

type DownloadFailure = {
  readonly kind: 'retryable' | 'blocked';
  readonly status: PreviewValue['status'];
};

export function DeliverablePreview({
  selected,
  onClose,
  onDenied = onClose,
}: {
  readonly selected: DeliverableSelection;
  readonly onClose: () => void;
  readonly onDenied?: () => void;
}) {
  const reading = usePreviewRead(selected);
  const [downloadFailure, setDownloadFailure] = useState<DownloadFailure>();
  const active = useRef(false);
  const readValue =
    reading.state.status === 'ready' && !reading.refreshing ? reading.state.value : undefined;
  const denied = readValue?.status === 'denied' || downloadFailure?.status === 'denied';
  useLayoutEffect(() => {
    if (denied) onDenied();
  }, [denied, onDenied]);
  const loadFailed =
    reading.state.status === 'error' ||
    readValue?.status === 'error' ||
    readValue?.status === 'unavailable';
  const { item, access, answerId } = selected;
  const format = previewFormat(item);
  const retryDownload =
    format === 'markdown' &&
    readValue?.bytes !== undefined &&
    downloadFailure?.kind === 'retryable';
  const value: PreviewValue | undefined =
    loadFailed || retryDownload ? readValue : (downloadFailure ?? readValue);
  const bytes = value?.bytes;
  const closeButton = useRef<HTMLButtonElement>(null);
  const readDetail = useAgentDetailRequest(access.agentId);
  const downloadCommand = useSessionMutation({
    send: async (_: void, { signal }) => {
      const bytes = await readDetail('deliverable-download', signal, (request) =>
        access.client.downloadAnswerDeliverable(access.agentId, answerId, item, {
          signal: request,
        }),
      );
      signal.throwIfAborted();
      saveDelivery(bytes, item.reference.name);
    },
  });
  const downloading = downloadCommand.isPending;
  useEffect(() => {
    focusTarget(closeButton.current, { preventScroll: true });
  }, [selected]);
  async function download() {
    if (active.current || downloadDisabled) return;
    active.current = true;
    try {
      await downloadCommand.run();
      setDownloadFailure(undefined);
    } catch (error) {
      if (!(error instanceof DOMException && error.name === 'AbortError')) {
        const status = downloadFailureStatus(error) ?? 'error';
        const retryable =
          (status === 'error' || status === 'unavailable') &&
          (error instanceof TransportError || (error instanceof ApiError && error.isRetryable));
        setDownloadFailure({ kind: retryable ? 'retryable' : 'blocked', status });
      }
    } finally {
      active.current = false;
    }
  }
  const content = bytes
    ? {
        path: item.reference.name,
        size_bytes: bytes.length,
        sha256: item.reference.sha256,
        content_base64: fileBase64(bytes),
      }
    : undefined;
  const imageMime = format === 'file' ? imageType(item.reference.name) : undefined;
  const text = content && !imageMime ? textContent(content) : undefined;
  const html = format === 'file' && htmlPreviewEnabled(item.reference.name);
  const source = text !== undefined && (
    <textarea
      className="agent-files__editor"
      aria-label={`Contents of ${item.reference.name}`}
      value={text}
      readOnly
      spellCheck={html ? undefined : false}
      onKeyDown={(event) => {
        if (!html && (event.metaKey || event.ctrlKey) && event.key === 's') event.preventDefault();
      }}
    />
  );
  let placeholder: string | undefined;
  if (reading.state.status === 'error' || value?.status === 'error')
    placeholder = html ? 'Preview couldn’t load.' : 'Preview failed; retry.';
  else if (!value) placeholder = 'Loading preview…';
  else if (value.tooLarge)
    placeholder = html
      ? 'This file exceeds the 1 MiB preview limit.'
      : 'Preview exceeds the 1 MiB limit. Download to view this file.';
  else if (value.unsupported) placeholder = 'Preview is not supported; download to view this file.';
  else if (!content) placeholder = statusText[value.status];
  const sourceLabel =
    item.reference.resource.kind === 'document'
      ? `Document revision ${item.reference.resource.revision}`
      : item.reference.resource.kind === 'live_file'
        ? 'Live file'
        : 'Published artifact';
  const downloadInterrupted =
    !loadFailed &&
    (downloadFailure?.status === 'error' || downloadFailure?.status === 'unavailable') &&
    (format !== 'markdown' || (readValue?.tooLarge && downloadFailure.kind === 'retryable'));
  const downloadValue = downloadInterrupted ? readValue : value;
  const downloadDisabled =
    !downloadValue || !['ready', 'unchecked', 'version_changed'].includes(downloadValue.status);
  const retry = () => {
    setDownloadFailure(undefined);
    reading.reload();
  };
  if (downloadInterrupted) placeholder = 'Download unavailable. Try downloading again.';
  if (denied) return null;
  return (
    <aside
      className={styles.preview}
      aria-label="Deliverable preview"
      aria-busy={!value && reading.state.status !== 'error'}
      onKeyDown={(event) => {
        if (event.key === 'Escape' && !event.defaultPrevented) {
          event.preventDefault();
          onClose();
        }
      }}
    >
      <HtmlPreviewHeader
        name={item.reference.name}
        sourceLabel={sourceLabel}
        closeRef={closeButton}
        onClose={onClose}
        download={
          html
            ? undefined
            : {
                run: () => void download(),
                disabled: downloadDisabled,
                busy: downloading,
                retry: retryDownload,
              }
        }
      />
      {html ? (
        <HtmlPreview
          name={item.reference.name}
          sourceLabel={sourceLabel}
          source={text}
          editor={source}
          fallback={
            !value && !loadFailed ? (
              <AsyncStatus as="p" live="polite" className="html-preview__loading">
                Loading preview…
              </AsyncStatus>
            ) : (
              <HtmlPreviewMessage
                message={placeholder ?? 'This file does not contain readable HTML.'}
                detail={loadFailed ? 'The original file is checked when you retry.' : undefined}
                onRetry={loadFailed ? retry : undefined}
              />
            )
          }
          busy={downloading}
          downloadDisabled={downloadDisabled}
          onDownload={() => void download()}
          onClose={onClose}
        />
      ) : (
        <div
          className={styles.body}
          role="region"
          aria-label="Preview content"
          tabIndex={format === 'markdown' ? 0 : undefined}
        >
          {content && value?.status === 'version_changed' ? (
            <AsyncStatus as="p" live="polite">
              {statusText[value.status]}
            </AsyncStatus>
          ) : null}
          {loadFailed ? (
            <HtmlPreviewMessage message={placeholder ?? 'Preview failed; retry.'} onRetry={retry} />
          ) : placeholder !== undefined ? (
            <AsyncStatus as="p" live="polite">
              {placeholder}
            </AsyncStatus>
          ) : content && imageMime ? (
            <DeliverableImagePreview
              name={item.reference.name}
              source={`data:${imageMime};base64,${content.content_base64}`}
            />
          ) : format === 'markdown' && text !== undefined ? (
            <MessageContent content={text} inertResources />
          ) : content ? (
            <section
              className="agent-files__preview"
              data-file-selected
              aria-label="File preview"
              aria-busy={false}
            >
              {source || (
                <AsyncStatus
                  kind="empty"
                  className="agent-files__empty"
                  message="Preview unavailable. Download this file to view its contents."
                />
              )}
            </section>
          ) : null}
        </div>
      )}
    </aside>
  );
}

function DeliverableImagePreview({
  name,
  source,
}: {
  readonly name: string;
  readonly source: string;
}) {
  const [expanded, setExpanded] = useState(false);
  const close = () => setExpanded(false);
  return (
    <>
      <ImagePreview name={name} source={source} onToggle={() => setExpanded(true)} />
      {expanded ? (
        <Modal open headless title={name} placement="image-viewer-dialog" onClose={close}>
          <ImagePreview expanded name={name} source={source} onToggle={close} />
        </Modal>
      ) : null}
    </>
  );
}
