import { vi } from 'vitest';
import { Composer } from './Composer';
import type { UploadAttachment, UploadedAttachment } from './attachments';

export function receipt(file: File): UploadedAttachment {
  return {
    id: 'att_1',
    agentId: 'agt_1',
    name: file.name,
    path: `/home/attachments/agt_1/att_1/${file.name}`,
    size: file.size,
    mediaType: file.type,
    sha256: 'a'.repeat(64),
  };
}

export function surface(upload: UploadAttachment, onSend = vi.fn(), allowed = true) {
  return (
    <Composer
      status="ready"
      running={false}
      busy={false}
      inputAvailability={{ allowed }}
      uploadAttachment={upload}
      onSend={onSend}
      onStop={vi.fn()}
    />
  );
}
