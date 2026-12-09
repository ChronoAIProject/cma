import { useEffect, useRef, useState } from 'react';
import { useAgentDetailRequest } from '../data/agentDetails/request';
import { useCommand } from '../data/command';
import { fileBase64 } from '../api/agentFiles';
import { Button } from '../ui/Button';
import { AsyncStatus } from '../ui/AsyncStatus';
import { focusTarget } from '../ui/focus';
import { Modal } from '../ui/Modal';
import { FilePreview, imageType, textContent } from './files/FilePreview';
import { ImagePreview } from './files/ImagePreview';
import { MessageContent } from './MessageContent';
import type { DeliverableSelection } from './previewSelection';
import { previewFormat, usePreviewRead, type PreviewValue } from './previewRead';
import { downloadFailureStatus, statusText } from './AnswerDeliverables';
import { saveDelivery } from './saveDelivery';
import { htmlPreviewEnabled } from '../preview/HtmlPreview';

export function DeliverablePreview({
  selected,
  onClose,
}: {
  readonly selected: DeliverableSelection;
  readonly onClose: () => void;
}) {
  const reading = usePreviewRead(selected);
  const [failure, setFailure] = useState<PreviewValue>();
  const active = useRef(false);
  const value =
    failure ??
    (reading.state.status === 'ready' && !reading.refreshing ? reading.state.value : undefined);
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
    } catch (error) {
      if (!(error instanceof DOMException && error.name === 'AbortError'))
        setFailure({ status: downloadFailureStatus(error) ?? 'error' });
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
      <header className="delivery-preview__header">
        <h2>{item.reference.name}</h2>
        <Button size="sm" onClick={onClose} aria-label="Close preview">
          Close preview
        </Button>
      </header>
      <div className="delivery-preview__body">
        <p>
          {item.reference.resource.kind === 'document'
            ? `Document revision ${item.reference.resource.revision}`
            : item.reference.resource.kind === 'live_file'
              ? 'Live file'
              : 'Published artifact'}
        </p>
        <div className="delivery-preview__actions">
          {html && text !== undefined ? null : (
            <Button
              size="sm"
              aria-label={`Download ${item.reference.name}`}
              disabled={
                downloading ||
                !value ||
                !['ready', 'unchecked', 'version_changed'].includes(value.status)
              }
              onClick={() => void download()}
            >
              {downloading ? 'Downloading…' : 'Download'}
            </Button>
          )}
          {reading.state.status === 'error' || (value && value.status !== 'ready') ? (
            <Button
              size="sm"
              onClick={() => {
                setFailure(undefined);
                reading.reload();
              }}
            >
              Retry preview
            </Button>
          ) : null}
        </div>
        {value && value.status !== 'error' && content ? (
          <AsyncStatus as="p" live="polite">
            {statusText[value.status]}
          </AsyncStatus>
        ) : null}
        {reading.state.status === 'error' || value?.status === 'error' ? (
          <AsyncStatus as="p" live="polite">
            {html ? 'Preview couldn’t load.' : 'Preview failed; retry.'}
          </AsyncStatus>
        ) : !value ? (
          <AsyncStatus as="p" live="polite">
            Loading preview…
          </AsyncStatus>
        ) : value.tooLarge ? (
          <AsyncStatus as="p" live="polite">
            {html
              ? 'This file exceeds the 1 MiB preview limit.'
              : 'Preview exceeds the 1 MiB limit. Download to view this file.'}
          </AsyncStatus>
        ) : value.unsupported ? (
          <AsyncStatus as="p" live="polite">
            Preview is not supported; download to view this file.
          </AsyncStatus>
        ) : !content ? (
          <AsyncStatus as="p" live="polite">
            {statusText[value.status as keyof typeof statusText]}
          </AsyncStatus>
        ) : imageMime ? (
          <DeliverableImagePreview
            name={item.reference.name}
            source={`data:${imageMime};base64,${content.content_base64}`}
          />
        ) : format === 'markdown' && text !== undefined ? (
          <div className="delivery-preview__document">
            <MessageContent content={text} inertResources />
          </div>
        ) : (
          <FilePreview
            file={{
              path: item.reference.name,
              name: item.reference.name,
              kind: 'file',
              size_bytes: item.reference.size_bytes,
              hidden: false,
            }}
            content={content}
            draft={text}
            loading={false}
            busy={downloading}
            readOnly
            hideHeader
            onDraft={() => {}}
            onSave={() => {}}
            onReload={() => {}}
            onDownload={() => void download()}
            onDelete={() => {}}
          />
        )}
      </div>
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
