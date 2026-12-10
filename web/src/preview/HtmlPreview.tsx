import { useEffectEvent, useLayoutEffect, useRef, useState, type ReactNode } from 'react';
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

export function htmlPreviewEnabled(name: string) {
  return import.meta.env.VITE_HTML_PREVIEW_ENABLED === 'true' && /\.html?$/i.test(name);
}

const filteredNotice = 'Some scripts or external links were removed from this static preview.';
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
}: {
  readonly name: string;
  readonly sourceLabel?: string;
  readonly onClose: () => void;
}) {
  return (
    <header className="html-preview__header">
      <h2 title={name}>{name}</h2>
      {sourceLabel ? <span className="html-preview__source">{sourceLabel}</span> : null}
      <Button
        icon={<IconCloseOutline16 />}
        aria-label="Close preview"
        title="Close preview"
        onClick={onClose}
      />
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
  const [result, setResult] = useState<{ kind: Result; blocked: boolean }>();
  const [attempt, retry] = useState(0);
  useLayoutEffect(() => {
    const element = frame.current!;
    const target = element.contentWindow!;
    const generation = crypto.randomUUID();
    let phase: 'ready' | 'result' | 'settled' = 'ready';
    const deadline = window.setTimeout(() => {
      phase = 'settled';
      setResult({ kind: 'failed', blocked: false });
    }, 5000);
    function receive(event: MessageEvent<unknown>) {
      if (event.source !== target || event.origin !== 'null') return;
      const data = event.data;
      if (!Array.isArray(data) || data[0] !== generation) return;
      const kind = data[1];
      if (data.length === 2 && kind === 'ready' && phase === 'ready') {
        phase = 'result';
        target.postMessage([generation, 'render', source], '*');
      } else if (data.length === 2 && phase !== 'ready' && kind === 'escape') {
        escape(element);
      } else if (
        phase === 'result' &&
        data.length === 3 &&
        typeof kind === 'string' &&
        Object.hasOwn(statusText, kind) &&
        typeof data[2] === 'boolean'
      ) {
        phase = 'settled';
        window.clearTimeout(deadline);
        setResult({ kind: kind as Result, blocked: data[2] });
      }
    }
    window.addEventListener('message', receive);
    element.src = `/html-preview-renderer.html#${generation}`;
    return () => {
      window.clearTimeout(deadline);
      window.removeEventListener('message', receive);
    };
  }, [source, attempt]);

  const message = result && statusText[result.kind];
  return (
    <>
      <AsyncStatus as="p" live="polite" hidden={!!result} className="html-preview__loading">
        {result ? null : 'Loading preview…'}
      </AsyncStatus>
      <AsyncStatus as="p" live="polite" className="html-preview__notice" hidden={!result?.blocked}>
        {result?.blocked ? (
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
            result.kind === 'failed'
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
  readonly downloadDisabled?: boolean;
  readonly sourceLabel?: string;
  readonly onDownload: () => void;
  readonly onClose: () => void;
}) {
  const [mode, setMode] = useState<'preview' | 'code'>('preview');
  const [expanded, setExpanded] = useState(false);
  const expand = useRef<HTMLButtonElement>(null);
  const exit = useRef<HTMLButtonElement>(null);
  const expandLabel = expanded ? 'Exit expanded view' : 'Expand preview';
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
          disabled={!expanded && source === undefined}
          onClick={expanded ? collapse : () => setExpanded(true)}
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
        {source === undefined ? (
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
