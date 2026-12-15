import { useEffect, useLayoutEffect, useRef, useState } from 'react';
import { useAgentDetailRequest } from '../data/agentDetails/request';
import { useCommand } from '../data/command';
import { fileBase64 } from '../api/agentFiles';
import { Button } from '../ui/Button';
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
  const [downloadFailure, setDownloadFailure] = useState<PreviewValue>();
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
  const value = loadFailed ? readValue : (downloadFailure ?? readValue);
  const bytes = value?.bytes;
  const root = useRef<HTMLElement>(null);
  const { item, access, answerId } = selected;
  const readDetail = useAgentDetailRequest(access.agentId);
  const downloadCommand = useCommand({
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
    focusTarget(root.current?.querySelector('button'), { preventScroll: true });
  }, [selected]);
  async function download() {
    if (active.current) return;
    active.current = true;
    try {
      await downloadCommand.run();
      setDownloadFailure(undefined);
    } catch (error) {
      if (!(error instanceof DOMException && error.name === 'AbortError'))
        setDownloadFailure({ status: downloadFailureStatus(error) ?? 'error' });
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
  const format = previewFormat(item);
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
    (downloadFailure?.status === 'error' || downloadFailure?.status === 'unavailable');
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
      ref={root}
      className="delivery-preview"
      aria-label="Deliverable preview"
      aria-busy={!value && reading.state.status !== 'error'}
      onKeyDown={(event) => {
        if (event.key === 'Escape' && !event.defaultPrevented) {
          event.preventDefault();
          onClose();
        }
      }}
    >
      {html ? (
        <>
          <HtmlPreviewHeader
            name={item.reference.name}
            sourceLabel={sourceLabel}
            onClose={onClose}
          />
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
        </>
      ) : (
        <>
          <header className="delivery-preview__header">
            <h2>{item.reference.name}</h2>
            <Button size="sm" onClick={onClose} aria-label="Close preview">
              Close preview
            </Button>
          </header>
          <div className="delivery-preview__body">
            <p>{sourceLabel}</p>
            <div className="delivery-preview__actions">
              <Button
                size="sm"
                aria-label={`Download ${item.reference.name}`}
                disabled={downloading || downloadDisabled}
                onClick={() => void download()}
              >
                {downloading ? 'Downloading…' : 'Download'}
              </Button>
            </div>
            {content && (value?.status === 'ready' || value?.status === 'version_changed') ? (
              <AsyncStatus as="p" live="polite">
                {statusText[value.status]}
              </AsyncStatus>
            ) : null}
            {loadFailed ? (
              <HtmlPreviewMessage
                message={placeholder ?? 'Preview failed; retry.'}
                onRetry={retry}
              />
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
              <div className="delivery-preview__document">
                <MessageContent content={text} inertResources />
              </div>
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
        </>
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
