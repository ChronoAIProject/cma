import { AsyncStatus } from '../ui/AsyncStatus';
import { useContext, useState } from 'react';
import { Button } from '../ui/Button';
import { Modal } from '../ui/Modal';
import { IconPaperclipOutline16 } from '../ui/icons';
import { attachmentImagePath, isAttachmentImage, useAttachmentImage } from './attachmentPreview';
import type { MessageAttachment } from './attachments';
import { ImagePreview } from './files/ImagePreview';
import { MessageMediaContext, type MessageMediaAccess } from './mediaSources';

export function SentAttachmentPreview({ file }: { readonly file: MessageAttachment }) {
  const access = useContext(MessageMediaContext);
  const [open, setOpen] = useState(false);
  if (!access || !attachmentImagePath(file, access.agentId)) {
    return (
      <>
        <IconPaperclipOutline16 />
        <span>{file.name}</span>
        {isAttachmentImage(file.media_type) ? <small>Preview unavailable</small> : null}
      </>
    );
  }
  return (
    <>
      <Button
        size="sm"
        icon={<IconPaperclipOutline16 />}
        aria-label={`Preview ${file.name}`}
        onClick={() => setOpen(true)}
      >
        <span>{file.name}</span>
      </Button>
      {open ? <AttachmentDialog access={access} file={file} close={() => setOpen(false)} /> : null}
    </>
  );
}

function AttachmentDialog({
  access,
  file,
  close,
}: {
  readonly access: MessageMediaAccess;
  readonly file: MessageAttachment;
  readonly close: () => void;
}) {
  const image = useAttachmentImage(access, file);
  return (
    <Modal
      open
      title={file.name}
      headless={image != null}
      recoverFocusOnContentChange
      placement="image-viewer-dialog"
      onClose={close}
    >
      {image != null ? (
        <ImagePreview expanded name={file.name} source={image} onToggle={close} />
      ) : (
        <AsyncStatus
          kind={image === null ? 'error' : 'loading'}
          message={image === null ? 'Image preview unavailable.' : 'Loading image preview…'}
        />
      )}
    </Modal>
  );
}
