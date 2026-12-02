import { useEffect, useState } from 'react';
import { attachmentSizeLimit, type MessageAttachment } from './attachments';
import type { MessageMediaAccess } from './mediaSources';

type AttachmentImage = Pick<MessageAttachment, 'path' | 'media_type' | 'size_bytes'>;

export function isAttachmentImage(mediaType: string) {
  return /^image\/(png|jpeg|gif|webp|avif)$/.test(mediaType);
}

export function attachmentImagePath(file: AttachmentImage, agentId: string) {
  const [root, owner, attachment, storedName, ...extra] = file.path
    .slice('/home/'.length)
    .split('/');
  // A manifest is message text. Only its exact uploaded-file shape can
  // address the already authorized Agent's files client. The label may differ.
  if (
    !isAttachmentImage(file.media_type) ||
    file.size_bytes <= 0 ||
    file.size_bytes > attachmentSizeLimit ||
    !file.path.startsWith('/home/') ||
    root !== 'attachments' ||
    owner !== agentId ||
    !/^att_[a-f0-9]{64}$/.test(attachment ?? '') ||
    storedName === undefined ||
    !/^[A-Za-z0-9_-][A-Za-z0-9._-]{0,119}$/.test(storedName) ||
    extra.length !== 0
  )
    return undefined;
  return file.path.slice('/home/'.length);
}

export function useAttachmentImage(
  access: MessageMediaAccess | undefined,
  file: AttachmentImage | undefined,
) {
  const { agentId, files } = access ?? {};
  const path = agentId && file ? attachmentImagePath(file, agentId) : undefined;
  const type = file?.media_type;
  const size = file?.size_bytes;
  const [result, setResult] = useState<{
    path: string;
    files: NonNullable<typeof files>;
    type: string;
    size: number;
    image: Blob | null;
  }>();

  useEffect(() => {
    if (!agentId || !files || !path || !type || size === undefined) return;
    const request = new AbortController();
    void files.download(agentId, path, { signal: request.signal }).then(
      (blob) => {
        if (!request.signal.aborted)
          setResult({
            path,
            files,
            type,
            size,
            image: blob.size === size ? blob.slice(0, size, type) : null,
          });
      },
      () => {
        if (!request.signal.aborted) setResult({ path, files, type, size, image: null });
      },
    );
    return () => request.abort();
  }, [agentId, files, path, size, type]);

  if (
    result?.path === path &&
    result?.files === files &&
    result?.type === type &&
    result?.size === size
  )
    return result?.image;
}
