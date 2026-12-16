import { useEffectEvent, useLayoutEffect, useRef, useState, type ReactNode, type Ref } from 'react';
import { PREVIEW_BYTES } from '../api/agentFiles';
import { AsyncStatus } from '../ui/AsyncStatus';
import { Button } from '../ui/Button';
import { focusFromPreviewFrame } from '../ui/focus';
import {
  IconCloseOutline16,
  IconDownloadOutline16,
  IconFullscreenOutline16,
  IconWarningOutline16,
} from '../ui/icons';
import { Modal } from '../ui/Modal';
import { Tab, TabList, TabPanel, Tabs } from '../ui/Tabs';
import './HtmlPreview.css';
import headerStyles from './PreviewHeader.module.css';

export function htmlPreviewEnabled(name: string) {
  return import.meta.env.VITE_HTML_PREVIEW_ENABLED === 'true' && /\.html?$/i.test(name);
}

const filteredNotice = 'Some content was removed from this static preview.';
const statusText = {
  rendered: null,
  filtered: null,
  'filtered-empty': 'No content remains to preview.',
  empty: 'No content remains to preview.',
  failed: 'Preview couldn’t load.',
} as const;
type Result = keyof typeof statusText;

export function HtmlPreviewHeader({
  name,
  sourceLabel,
  onClose,
  closeRef,
  download,
}: {
  readonly name: string;
  readonly sourceLabel?: string;
  readonly onClose: () => void;
  readonly closeRef?: Ref<HTMLButtonElement>;
  readonly download?: {
    readonly run: () => void;
    readonly disabled: boolean;
    readonly busy: boolean;
    readonly retry: boolean;
  };
}) {
  const extension = /\.[a-z\d]{1,10}$/i.exec(name)?.[0] ?? '';
  const stem = extension ? name.slice(0, -extension.length) : name;
  return (
    <header className={`html-preview__header ${headerStyles.header}`} data-download={!!download}>
      <h2 className={headerStyles.title} title={name} aria-label={name}>
        {download && extension ? (
          <>
            <span className={headerStyles.stem}>{stem}</span>
            <span>{extension}</span>
          </>
        ) : (
          name
        )}
      </h2>
      {sourceLabel &&
        (download ? (
          <span className={headerStyles.source} aria-live="polite">
            <span aria-hidden={download.retry || undefined}>{sourceLabel}</span>
            {download.retry ? <span>Download failed</span> : null}
          </span>
        ) : (
          <span className={headerStyles.badge}>{sourceLabel}</span>
        ))}
      <div className={headerStyles.actions}>
        {download ? (
          <Button
            size="responsive"
            icon={<IconDownloadOutline16 />}
            aria-label={download.retry ? 'Retry download' : `Download ${name}`}
            title={download.retry ? 'Retry download' : 'Download'}
            disabled={download.disabled}
            aria-disabled={download.busy || undefined}
            aria-busy={download.busy || undefined}
            data-visible-pending={(download.retry && download.busy) || undefined}
            onClick={download.busy ? undefined : download.run}
          />
        ) : null}
        <Button
          ref={closeRef}
          size={download ? 'responsive' : 'md'}
          icon={<IconCloseOutline16 />}
          aria-label="Close preview"
          title="Close preview"
          onClick={onClose}
        />
      </div>
    </header>
  );
}

export function HtmlPreviewMessage({
  message,
  detail,
  onRetry,
}: {
  readonly message: string;
  readonly detail?: string;
  readonly onRetry?: () => void;
}) {
  return (
    <div className="html-preview__message">
      <AsyncStatus as="div" live="polite">
        <p>{message}</p>
        {detail ? <p>{detail}</p> : null}
      </AsyncStatus>
      {onRetry ? (
        <Button size="sm" variant="primary" onClick={onRetry}>
          Retry preview
        </Button>
      ) : null}
    </div>
  );
}

function StaticFrame({
  source,
  name,
  onEscape,
}: {
  readonly source: string;
  readonly name: string;
  readonly onEscape: (frame: HTMLIFrameElement) => void;
}) {
  const frame = useRef<HTMLIFrameElement>(null);
  const escape = useEffectEvent(onEscape);
  const [result, setResult] = useState<Result>();
  const [attempt, retry] = useState(0);
  useLayoutEffect(() => {
    const element = frame.current!;
    const target = element.contentWindow!;
    const generation = crypto.randomUUID();
    let phase: 'ready' | 'result' | 'settled' = 'ready';
    const deadline = window.setTimeout(() => {
      phase = 'settled';
      setResult('failed');
    }, 5000);
    function receive(event: MessageEvent<unknown>) {
      if (event.source !== target || event.origin !== 'null') return;
      const data = event.data;
      if (!Array.isArray(data) || data.length !== 2 || data[0] !== generation) return;
      const kind = data[1];
      if (kind === 'ready' && phase === 'ready') {
        phase = 'result';
        target.postMessage([generation, 'render', source], '*');
      } else if (phase !== 'ready' && kind === 'escape') {
        escape(element);
      } else if (
        phase === 'result' &&
        typeof kind === 'string' &&
        Object.hasOwn(statusText, kind)
      ) {
        phase = 'settled';
        window.clearTimeout(deadline);
        setResult(kind as Result);
      }
    }
    window.addEventListener('message', receive);
    element.src = `/html-preview-renderer.html#${generation}`;
    return () => {
      window.clearTimeout(deadline);
      window.removeEventListener('message', receive);
    };
  }, [source, attempt]);

  const message = result && statusText[result];
  const filtered = result === 'filtered' || result === 'filtered-empty';
  return (
    <>
      <AsyncStatus as="p" live="polite" hidden={!!result} className="html-preview__loading">
        {result ? null : 'Loading preview…'}
      </AsyncStatus>
      <AsyncStatus as="p" live="polite" className="html-preview__notice" hidden={!filtered}>
        {filtered ? (
          <>
            <span aria-hidden="true">
              <IconWarningOutline16 />
            </span>
            {filteredNotice}
          </>
        ) : null}
      </AsyncStatus>
      {message ? (
        <HtmlPreviewMessage
          message={message}
          onRetry={
            result === 'failed'
              ? () => {
                  setResult(undefined);
                  retry(attempt + 1);
                }
              : undefined
          }
        />
      ) : (
        <iframe
          ref={frame}
          title={`Static HTML preview of ${name}`}
          sandbox="allow-scripts"
          referrerPolicy="no-referrer"
          allow="camera 'none'; microphone 'none'; geolocation 'none'; display-capture 'none'; clipboard-read 'none'; clipboard-write 'none'; payment 'none'; fullscreen 'none'; usb 'none'; serial 'none'; autoplay 'none'"
        />
      )}
    </>
  );
}

export function HtmlPreview({
  name,
  source,
  editor,
  fallback,
  busy,
  suspended = false,
  downloadDisabled,
  sourceLabel,
  onDownload,
  onClose,
}: {
  readonly name: string;
  readonly source?: string;
  readonly editor?: ReactNode;
  readonly fallback?: ReactNode;
  readonly busy: boolean;
  readonly suspended?: boolean;
  readonly downloadDisabled?: boolean;
  readonly sourceLabel?: string;
  readonly onDownload: () => void;
  readonly onClose: () => void;
}) {
  const [mode, setMode] = useState<'preview' | 'code'>('preview');
  const [expanded, setExpanded] = useState(false);
  if (suspended && expanded) setExpanded(false);
  const expand = useRef<HTMLButtonElement>(null);
  const exit = useRef<HTMLButtonElement>(null);
  const expandLabel = expanded ? 'Exit expanded view' : 'Expand preview';
  const expandUnavailable = !expanded && source === undefined;
  const collapse = () => setExpanded(false);
  const withinByteLimit =
    source !== undefined &&
    source.length <= PREVIEW_BYTES &&
    new TextEncoder().encode(source).length <= PREVIEW_BYTES;
  const onEscape = (frame: HTMLIFrameElement) => {
    focusFromPreviewFrame(frame, (expanded ? exit : expand).current);
    (expanded ? collapse : onClose)();
  };
  const view = (
    <Tabs selected={mode} onSelect={setMode}>
      <div className="html-preview__toolbar">
        <TabList label="HTML view" className="html-preview__segments">
          <Tab id="preview">Preview</Tab>
          <Tab id="code" isDisabled={source === undefined}>
            Code
          </Tab>
        </TabList>
        <Button
          ref={expanded ? exit : expand}
          icon={expanded ? <IconCloseOutline16 /> : <IconFullscreenOutline16 />}
          aria-label={expandLabel}
          title={expandLabel}
          aria-disabled={expandUnavailable || undefined}
          tabIndex={expandUnavailable ? -1 : undefined}
          onClick={expandUnavailable ? undefined : () => setExpanded(!expanded)}
        />
        <Button
          icon={<IconDownloadOutline16 />}
          aria-label={`Download ${name}`}
          title="Download"
          disabled={busy || downloadDisabled}
          onClick={onDownload}
        />
      </div>
      <TabPanel id="preview" className="html-preview__body">
        {suspended ? null : source === undefined ? (
          fallback
        ) : withinByteLimit ? (
          <StaticFrame key={source} source={source} name={name} onEscape={onEscape} />
        ) : (
          <HtmlPreviewMessage message="This file exceeds the 1 MiB preview limit." />
        )}
        <footer title="Scripts and external links are disabled in the static preview.">
          Static preview · Download for full interactivity.
        </footer>
      </TabPanel>
      <TabPanel id="code" className="html-preview__body">
        {editor}
      </TabPanel>
    </Tabs>
  );
  return expanded ? (
    <Modal
      open
      headless
      title={name}
      placement="image-viewer-dialog html-preview"
      onClose={collapse}
      getReturnFocus={() => expand.current}
    >
      <HtmlPreviewHeader
        name={name}
        sourceLabel={sourceLabel}
        onClose={() => {
          collapse();
          onClose();
        }}
      />
      {view}
    </Modal>
  ) : (
    <div
      className="html-preview"
      data-html-preview
      onKeyDown={(event) => {
        if (event.key !== 'Escape' || event.defaultPrevented) return;
        event.preventDefault();
        onClose();
      }}
    >
      {view}
    </div>
  );
}
