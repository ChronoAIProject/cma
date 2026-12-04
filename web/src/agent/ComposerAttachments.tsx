import { useEffect, useRef, useState } from 'react';
import { Button } from '../ui/Button';
import { AsyncStatus } from '../ui/AsyncStatus';
import { Presence } from '../ui/Presence';
import { IconCloseOutline16, IconPaperclipOutline16, IconPlusOutline16 } from '../ui/icons';
import { describeAttachment, type DraftAttachment } from './attachments';
import { isAttachmentImage, useAttachmentImage } from './attachmentPreview';
import type { MessageMediaAccess } from './mediaSources';
import './ComposerAttachments.css';

function AttachmentRow({
  item,
  access,
  enabled,
  locked,
  remove,
  retry,
}: {
  readonly item: DraftAttachment;
  readonly access?: MessageMediaAccess;
  readonly enabled: boolean;
  readonly locked: boolean;
  readonly remove: (key: string) => void;
  readonly retry: (key: string) => void;
}) {
  const { uploaded, file } = item;
  const description = describeAttachment(item);
  const name = description.name;
  const type = uploaded?.mediaType ?? description.mediaType;
  const preview = useAttachmentImage(
    access,
    file === undefined && item.status === 'ready' && uploaded !== undefined
      ? { path: uploaded.path, media_type: type, size_bytes: uploaded.size }
      : undefined,
  );
  const source = file ?? preview;
  const image = useRef<HTMLImageElement>(null);
  const [failed, setFailed] = useState<Blob>();
  const supported = isAttachmentImage(type);
  const imageSource = supported && source !== failed ? source : undefined;
  useEffect(() => {
    if (!imageSource || image.current === null) return;
    const value = URL.createObjectURL(imageSource);
    image.current.src = value;
    return () => URL.revokeObjectURL(value);
  }, [imageSource]);

  const previewUnavailable =
    supported && (preview === null || (source !== undefined && failed === source));
  const status =
    item.status === 'ready'
      ? 'Ready'
      : item.status === 'error' || item.status === 'reselect'
        ? item.error
        : item.status === 'uploading'
          ? 'Uploading…'
          : 'Queued';
  return (
    <li className="composer-attachments__item">
      <span className="composer-attachments__preview">
        {imageSource ? (
          <img ref={image} alt="" onError={() => setFailed(imageSource)} />
        ) : (
          <IconPaperclipOutline16 />
        )}
      </span>
      <div className="composer-attachments__info">
        <span title={name}>{name}</span>
        <small title={item.error}>
          {status === undefined ? null : (
            <AsyncStatus
              as="span"
              kind={
                item.status === 'ready'
                  ? 'complete'
                  : item.status === 'error' || item.status === 'reselect'
                    ? 'error'
                    : 'loading'
              }
              message={
                previewUnavailable && item.status === 'ready'
                  ? 'Ready · Preview unavailable'
                  : status
              }
            />
          )}
        </small>
      </div>
      {item.status === 'error' ? (
        <Button size="sm" disabled={!enabled || locked} onClick={() => retry(item.key)}>
          Retry
        </Button>
      ) : null}
      <Button
        size="sm"
        icon={<IconCloseOutline16 />}
        disabled={locked}
        aria-label={`Remove ${name}`}
        onClick={() => remove(item.key)}
      />
    </li>
  );
}

export function ComposerAttachments({
  items,
  attachmentMedia,
  error,
  dismissError,
  enabled,
  locked,
  remove,
  retry,
}: {
  readonly items: readonly DraftAttachment[];
  readonly attachmentMedia?: MessageMediaAccess;
  readonly error?: string;
  readonly dismissError: () => void;
  readonly enabled: boolean;
  readonly locked: boolean;
  readonly remove: (key: string) => void;
  readonly retry: (key: string) => void;
}) {
  return (
    <div className="composer-attachments">
      {items.length === 0 ? null : (
        <ul className="composer-attachments__list" aria-label="Attachments">
          {items.map((item) => (
            <AttachmentRow
              key={item.key}
              item={item}
              access={attachmentMedia}
              enabled={enabled}
              locked={locked}
              remove={remove}
              retry={retry}
            />
          ))}
        </ul>
      )}
      <Presence>
        {error === undefined ? null : (
          <p className="composer-attachments__error" role="alert">
            <span>{error}</span>
            <Button
              size="sm"
              icon={<IconCloseOutline16 />}
              aria-label="Dismiss attachment notice"
              title="Dismiss attachment notice"
              onClick={dismissError}
            />
          </p>
        )}
      </Presence>
    </div>
  );
}

export function ComposerAttachmentPicker({
  enabled,
  locked,
  add,
}: {
  readonly enabled: boolean;
  readonly locked: boolean;
  readonly add: (files: readonly File[]) => void;
}) {
  const picker = useRef<HTMLInputElement>(null);
  return (
    <div className="composer-attachments__picker">
      <input
        ref={picker}
        type="file"
        multiple
        className="sr-only"
        tabIndex={-1}
        aria-label="Choose attachments"
        disabled={!enabled || locked}
        onChange={(event) => {
          add(Array.from(event.target.files ?? []));
          event.target.value = '';
        }}
      />
      <Button
        size="sm"
        icon={<IconPlusOutline16 />}
        disabled={!enabled || locked}
        aria-label="Attach files"
        title="Attach files, paste images or drop files (up to 20 MiB each)"
        onClick={() => picker.current?.click()}
      />
    </div>
  );
}
