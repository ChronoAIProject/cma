import { useEffectEvent, useLayoutEffect, useRef, useState, type ReactNode } from 'react';
import { PREVIEW_BYTES } from '../api/agentFiles';
import { AsyncStatus } from '../ui/AsyncStatus';
import { Button } from '../ui/Button';
import { focusFromPreviewFrame } from '../ui/focus';
import { IconCloseOutline16, IconDownloadOutline16, IconFullscreenOutline16 } from '../ui/icons';
import { Modal } from '../ui/Modal';
import { Tab, TabList, TabPanel, Tabs } from '../ui/Tabs';
import '../agent/DeliverablePreview.css';
import '../agent/environment/AgentComputer.css';
import './HtmlPreview.css';

export function htmlPreviewEnabled(name: string) {
  return import.meta.env.VITE_HTML_PREVIEW_ENABLED === 'true' && /\.html?$/i.test(name);
}

const filteredNotice = 'Some content was removed from this preview.';
const statusText = {
  rendered: null,
  filtered: filteredNotice,
  'filtered-empty': filteredNotice,
  empty: 'No content remains to preview.',
  failed: 'Preview couldn’t load.',
} as const;
type Result = keyof typeof statusText;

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

  const message = result === undefined ? 'Loading preview…' : statusText[result];
  return (
    <>
      <AsyncStatus as="p" live="polite" hidden={!message}>
        {message}
      </AsyncStatus>
      {result === 'failed' ? (
        <Button
          size="sm"
          onClick={() => {
            setResult(undefined);
            retry(attempt + 1);
          }}
        >
          Retry preview
        </Button>
      ) : null}
      {result === 'filtered-empty' ? <p>{statusText.empty}</p> : null}
      {result !== 'failed' && result !== 'empty' && result !== 'filtered-empty' ? (
        <iframe
          ref={frame}
          title={`Static HTML preview of ${name}`}
          sandbox="allow-scripts"
          referrerPolicy="no-referrer"
          allow="camera 'none'; microphone 'none'; geolocation 'none'; display-capture 'none'; clipboard-read 'none'; clipboard-write 'none'; payment 'none'; fullscreen 'none'; usb 'none'; serial 'none'; autoplay 'none'"
        />
      ) : null}
    </>
  );
}

export function HtmlPreview({
  name,
  source,
  editor,
  busy,
  onDownload,
  onClose,
}: {
  readonly name: string;
  readonly source: string;
  readonly editor: ReactNode;
  readonly busy: boolean;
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
    source.length <= PREVIEW_BYTES && new TextEncoder().encode(source).length <= PREVIEW_BYTES;
  const onEscape = (frame: HTMLIFrameElement) => {
    focusFromPreviewFrame(frame, (expanded ? exit : expand).current);
    (expanded ? collapse : onClose)();
  };
  const view = (
    <Tabs selected={mode} onSelect={setMode}>
      <div className="delivery-preview__actions html-preview__toolbar">
        <TabList label="HTML view" className="agent-computer__tabs">
          <Tab id="preview">Preview</Tab>
          <Tab id="code">Code</Tab>
        </TabList>
        <Button
          ref={expanded ? exit : expand}
          icon={expanded ? <IconCloseOutline16 /> : <IconFullscreenOutline16 />}
          aria-label={expandLabel}
          title={expandLabel}
          onClick={expanded ? collapse : () => setExpanded(true)}
        />
        <Button
          icon={<IconDownloadOutline16 />}
          aria-label={`Download ${name}`}
          title="Download"
          disabled={busy}
          onClick={onDownload}
        />
      </div>
      <TabPanel id="preview" className="html-preview__body">
        {withinByteLimit ? (
          <StaticFrame key={source} source={source} name={name} onEscape={onEscape} />
        ) : (
          <AsyncStatus as="p" live="polite">
            This file exceeds the 1 MiB preview limit.
          </AsyncStatus>
        )}
        <footer>
          Static preview · Scripts and external links are disabled. Download the original file for
          full interactivity.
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
      <header className="delivery-preview__header">
        <h2>{name}</h2>
        <Button
          icon={<IconCloseOutline16 />}
          aria-label="Close preview"
          onClick={() => {
            collapse();
            onClose();
          }}
        />
      </header>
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
