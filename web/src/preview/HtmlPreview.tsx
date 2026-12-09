import { useLayoutEffect, useRef, useState, type ReactNode } from 'react';
import { PREVIEW_BYTES } from '../api/agentFiles';
import { AsyncStatus } from '../ui/AsyncStatus';
import { Button } from '../ui/Button';
import { IconCloseOutline16, IconDownloadOutline16, IconFullscreenOutline16 } from '../ui/icons';
import { Tab, TabList, TabPanel, Tabs } from '../ui/Tabs';
import './HtmlPreview.css';

export function htmlPreviewEnabled(name: string) {
  return import.meta.env.VITE_HTML_PREVIEW_ENABLED === 'true' && /\.html?$/i.test(name);
}

const statusText = {
  loading: 'Loading preview…',
  filtered: 'Some content was removed from this preview.',
  empty: 'No content remains to preview.',
  failed: 'Preview couldn’t load.',
} as const;
type Result = keyof typeof statusText | 'rendered';

function StaticFrame({
  source,
  name,
  onEscape,
}: {
  readonly source: string;
  readonly name: string;
  readonly onEscape: () => void;
}) {
  const frame = useRef<HTMLIFrameElement>(null);
  const escape = useRef(onEscape);
  const [result, setResult] = useState<Result>('loading');
  const [attempt, retry] = useState(0);
  useLayoutEffect(() => {
    escape.current = onEscape;
  }, [onEscape]);
  useLayoutEffect(() => {
    const element = frame.current!;
    const target = element.contentWindow!;
    const generation = crypto.randomUUID();
    let ready = false;
    let settled = false;
    const fail = () => {
      settled = true;
      setResult('failed');
    };
    const deadline = window.setTimeout(fail, 5000);
    function receive(event: MessageEvent<unknown>) {
      if (event.source !== target || event.origin !== 'null') return;
      const data = event.data;
      if (!Array.isArray(data) || data.length !== 2 || data[0] !== generation) return;
      const kind = data[1];
      if (kind === 'ready' && !ready && !settled) {
        ready = true;
        target.postMessage([generation, 'render', source], '*');
      } else if (ready && kind === 'escape') {
        escape.current();
      } else if (
        ready &&
        !settled &&
        (kind === 'rendered' || kind === 'filtered' || kind === 'empty' || kind === 'failed')
      ) {
        settled = true;
        window.clearTimeout(deadline);
        setResult(kind);
      }
    }
    window.addEventListener('message', receive);
    element.src = `/html-preview-renderer.html#${generation}`;
    return () => {
      window.clearTimeout(deadline);
      window.removeEventListener('message', receive);
    };
  }, [source, attempt]);

  return (
    <>
      {result !== 'rendered' ? (
        <AsyncStatus as="p" live="polite">
          {statusText[result]}
        </AsyncStatus>
      ) : null}
      {result === 'failed' ? (
        <Button
          size="sm"
          onClick={() => {
            setResult('loading');
            retry(attempt + 1);
          }}
        >
          Retry preview
        </Button>
      ) : null}
      {result !== 'failed' && result !== 'empty' ? (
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
}: {
  readonly name: string;
  readonly source: string;
  readonly editor: ReactNode;
  readonly busy: boolean;
  readonly onDownload: () => void;
}) {
  const [mode, setMode] = useState<'preview' | 'code'>('preview');
  const [expanded, setExpanded] = useState(false);
  const panel = useRef<HTMLDivElement>(null);
  const expand = useRef<HTMLButtonElement>(null);
  const withinLimit =
    source.length <= PREVIEW_BYTES && new TextEncoder().encode(source).length <= PREVIEW_BYTES;
  const toggleExpanded = () => {
    setExpanded(!expanded);
    expand.current?.focus();
  };
  const close = () =>
    panel.current?.parentElement?.dispatchEvent(
      new KeyboardEvent('keydown', { key: 'Escape', bubbles: true, cancelable: true }),
    );
  const escape = () => (expanded ? toggleExpanded() : close());
  return (
    <div
      ref={panel}
      className="html-preview"
      data-expanded={expanded}
      onKeyDown={(event) => {
        if (event.key !== 'Escape' || !expanded) return;
        event.preventDefault();
        toggleExpanded();
      }}
    >
      {expanded ? (
        <div className="html-preview__heading">
          <strong>{name}</strong>
          <Button
            icon={<IconCloseOutline16 />}
            aria-label="Close preview"
            onClick={() => {
              setExpanded(false);
              close();
            }}
          />
        </div>
      ) : null}
      <Tabs selected={mode} onSelect={setMode}>
        <div className="html-preview__toolbar">
          <TabList label="HTML view" className="html-preview__tabs">
            <Tab id="preview">Preview</Tab>
            <Tab id="code">Code</Tab>
          </TabList>
          <Button
            ref={expand}
            icon={expanded ? <IconCloseOutline16 /> : <IconFullscreenOutline16 />}
            aria-label={expanded ? 'Exit expanded view' : 'Expand preview'}
            title={expanded ? 'Exit expanded view' : 'Expand preview'}
            onClick={toggleExpanded}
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
          {withinLimit ? (
            <StaticFrame key={source} source={source} name={name} onEscape={escape} />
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
    </div>
  );
}
