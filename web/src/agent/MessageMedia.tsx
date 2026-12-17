import { AsyncStatus } from '../ui/AsyncStatus';
import { useContext, useEffect, useRef, useState } from 'react';
import type { AgentFilesClient } from '../api/agentFiles';
import { useMessageMedia } from '../data/agentAuxiliary/media';
import { Button } from '../ui/Button';
import {
  MessageMediaContext,
  messageFilePath,
  messageMediaType,
  safeHttpUrl,
} from './mediaSources';

export function MessageMedia({
  src,
  label,
  image = false,
}: {
  readonly src: string;
  readonly label: string;
  readonly image?: boolean;
}) {
  const access = useContext(MessageMediaContext);
  const remote = safeHttpUrl(src);
  const path = remote ? undefined : messageFilePath(src, access?.workingDirectory);
  const type = messageMediaType(remote ?? path ?? '') ?? (remote && image ? 'image/*' : undefined);
  if (!type) return <span>{label || src}</span>;
  if (remote) return <MediaDisplay url={remote} remote type={type} label={label} image={image} />;
  if (!path || !access) return <span>{label || src}</span>;
  return (
    <LocalMedia
      files={access.files}
      agentId={access.agentId}
      path={path}
      type={type}
      label={label}
      image={image}
    />
  );
}

function LocalMedia({
  files,
  agentId,
  path,
  type,
  label,
  image,
}: {
  readonly files: AgentFilesClient;
  readonly agentId: string;
  readonly path: string;
  readonly type: string;
  readonly label: string;
  readonly image: boolean;
}) {
  const container = useRef<HTMLSpanElement>(null);
  const [visible, setVisible] = useState(() => typeof IntersectionObserver === 'undefined');
  const [attempt, setAttempt] = useState(0);
  const { url, failed } = useMessageMedia(files, agentId, path, type, visible, attempt);

  useEffect(() => {
    if (typeof IntersectionObserver === 'undefined') return;
    const observer = new IntersectionObserver((entries) => {
      if (entries.some((entry) => entry.isIntersecting)) {
        setVisible(true);
        observer.disconnect();
      }
    });
    if (container.current) observer.observe(container.current);
    return () => observer.disconnect();
  }, []);

  return (
    <MediaDisplay
      ref={container}
      url={url}
      fileName={path.split('/').at(-1)}
      type={type}
      label={label}
      image={image}
      failed={failed}
      onRetry={() => setAttempt((value) => value + 1)}
    />
  );
}

function MediaDisplay({
  ref,
  url,
  fileName,
  remote,
  type,
  label,
  image,
  failed,
  onRetry,
}: {
  readonly ref?: React.Ref<HTMLSpanElement>;
  readonly url?: string;
  readonly fileName?: string;
  readonly remote?: boolean;
  readonly type: string;
  readonly label: string;
  readonly image: boolean;
  readonly failed?: boolean;
  readonly onRetry?: () => void;
}) {
  const [rejected, setRejected] = useState<string>();
  return (
    <span className="agent-content__media" ref={ref}>
      {failed || (url !== undefined && rejected === url) ? (
        <AsyncStatus as="span" className="agent-content__media-status" live="polite">
          {label || 'Media'} — preview unavailable.
          <Button
            size="sm"
            onClick={() => {
              setRejected(undefined);
              onRetry?.();
            }}
          >
            Retry preview
          </Button>
        </AsyncStatus>
      ) : url === undefined ? (
        <AsyncStatus as="span" className="agent-content__media-status" live="polite">
          Loading {label || 'media'}…
        </AsyncStatus>
      ) : type.startsWith('image/') ? (
        <img
          src={url}
          alt={label}
          loading="lazy"
          referrerPolicy="no-referrer"
          onError={() => setRejected(url)}
        />
      ) : type.startsWith('audio/') ? (
        <audio
          src={url}
          aria-label={label || 'Audio'}
          controls
          preload="none"
          onError={() => setRejected(url)}
        />
      ) : (
        <video
          src={url}
          aria-label={label || 'Video'}
          controls
          preload="metadata"
          onError={() => setRejected(url)}
        />
      )}
      {url === undefined || image ? null : (
        <a
          href={url}
          download={fileName}
          target={remote ? '_blank' : undefined}
          rel="noopener noreferrer"
        >
          {label || 'Open media'}
        </a>
      )}
    </span>
  );
}
