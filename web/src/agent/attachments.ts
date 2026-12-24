export const attachmentLimit = 10;
export const attachmentSizeLimit = 20 * 1024 * 1024;

/** Some screenshot clipboards expose file items without populating FileList. */
export function transferredFiles(transfer: DataTransfer): readonly File[] {
  const files = Array.from(transfer.files ?? []);
  // The two collections usually describe the same files. Prefer FileList so
  // one paste/drop never uploads both representations of each attachment.
  if (files.length > 0) return files;
  return Array.from(transfer.items ?? []).flatMap((item) => {
    if (item.kind !== 'file') return [];
    const file = item.getAsFile();
    return file === null ? [] : [file];
  });
}

export interface UploadedAttachment {
  readonly id: string;
  readonly agentId: string;
  readonly name: string;
  readonly path: string;
  readonly size: number;
  readonly mediaType: string;
  readonly sha256: string;
}

export interface AttachmentDescription {
  readonly name: string;
  readonly size: number;
  readonly mediaType: string;
}

export type DraftAttachment = {
  readonly key: string;
  /** A file that comes back with an earlier message has only what the message says about it. */
  readonly uploaded?: Pick<UploadedAttachment, 'path' | 'size' | 'mediaType'> &
    Partial<UploadedAttachment>;
  readonly error?: string;
} & (
  | { readonly file: File; readonly status: 'queued' | 'uploading' | 'ready' | 'error' }
  | {
      readonly file?: undefined;
      readonly description: AttachmentDescription;
      readonly status: 'ready' | 'reselect';
    }
);

export function describeAttachment(item: DraftAttachment): AttachmentDescription {
  return item.file === undefined
    ? item.description
    : { name: item.file.name, size: item.file.size, mediaType: item.file.type };
}

export type UploadAttachment = (
  file: File,
  options: { readonly idempotencyKey: string; readonly signal: AbortSignal },
) => Promise<UploadedAttachment>;

export const attachmentMarker =
  '\n\nAttached files are available in the sandbox. Read the relevant files at these paths; images can be opened with your image tool:\n';
export const attachmentOnlyPrompt = 'Please review the attached files.';

export interface MessageAttachment {
  readonly name: string;
  readonly path: string;
  readonly media_type: string;
  readonly size_bytes: number;
}

/** Presentation only: malformed or manually edited manifests remain visible verbatim. */
export function splitAttachmentMessage(
  content: string,
): { readonly text: string; readonly files: readonly MessageAttachment[] } | undefined {
  const index = content.lastIndexOf(attachmentMarker);
  if (index < 0) return undefined;
  try {
    const files: unknown = JSON.parse(content.slice(index + attachmentMarker.length));
    if (!Array.isArray(files) || files.length === 0 || files.length > attachmentLimit) return;
    const valid = files.every((file: unknown) => {
      if (typeof file !== 'object' || file === null) return false;
      const value = file as Record<string, unknown>;
      return (
        typeof value.name === 'string' &&
        typeof value.path === 'string' &&
        value.path.startsWith('/home/attachments/') &&
        typeof value.media_type === 'string' &&
        typeof value.size_bytes === 'number' &&
        Number.isSafeInteger(value.size_bytes) &&
        value.size_bytes >= 0
      );
    });
    return valid
      ? { text: content.slice(0, index), files: files as MessageAttachment[] }
      : undefined;
  } catch {
    return undefined;
  }
}

export interface UserMessagePresentation {
  readonly text: string;
  readonly files?: readonly MessageAttachment[];
  readonly copyText: string;
}

export function presentUserMessage(content: string): UserMessagePresentation {
  const message = splitAttachmentMessage(content);
  if (message === undefined) return { text: content, copyText: content };
  return {
    ...message,
    // Stored messages use the same text for a generated prompt and a matching typed caption.
    copyText:
      message.text === '' || message.text === attachmentOnlyPrompt
        ? message.files.map((file) => file.name).join('\n')
        : message.text,
  };
}

/** Keep the display name from the draft and the destination from the upload receipt. */
export function toMessageAttachment(item: DraftAttachment): MessageAttachment | undefined {
  const { uploaded } = item;
  if (item.status !== 'ready' || uploaded === undefined) return undefined;
  return {
    name: describeAttachment(item).name,
    path: uploaded.path,
    media_type: uploaded.mediaType,
    size_bytes: uploaded.size,
  };
}

export function attachmentMessage(content: string, items: readonly DraftAttachment[]): string {
  if (items.length === 0) return content.trim();
  const manifest = items.map(toMessageAttachment);
  if (manifest.includes(undefined)) return '';
  return `${content.trim() || attachmentOnlyPrompt}${attachmentMarker}${JSON.stringify(manifest, null, 2)}`;
}

/** What was in the message box before `attachmentMessage`. The files are still in the Sandbox. */
export function messageDraft(message: string): {
  readonly content: string;
  readonly attachments: readonly DraftAttachment[];
} {
  const { text, files = [] } = splitAttachmentMessage(message) ?? { text: message };
  return {
    content: files.length > 0 && text === attachmentOnlyPrompt ? '' : text,
    attachments: files.map(({ name, path, media_type: mediaType, size_bytes: size }, index) => ({
      key: `${String(index)}:${path}`,
      status: 'ready',
      description: { name, size, mediaType },
      uploaded: { path, size, mediaType },
    })),
  };
}
