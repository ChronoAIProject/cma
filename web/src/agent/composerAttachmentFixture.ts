import type { UploadedAttachment } from './attachments';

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
