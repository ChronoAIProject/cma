import { expect, it } from 'vitest';
import { attachmentImagePath } from './attachmentPreview';
import type { MessageAttachment } from './attachments';

const agent = 'agt_1';
const root = `attachments/${agent}/att_${'a'.repeat(64)}`;
const image: MessageAttachment = {
  name: '截图.png',
  path: `/home/${root}/__.png`,
  media_type: 'image/png',
  size_bytes: 68,
};

it('previews the stored path even when the original label does not match its basename', () => {
  expect(attachmentImagePath(image, agent)).toBe(`${root}/__.png`);
});

it.each([
  `/home/attachments/agt_other/att_${'a'.repeat(64)}/__.png`,
  `/home/attachments/${agent}/unrecognized/__.png`,
  `/home/${root}/../__.png`,
  `/home/${root}/.hidden.png`,
  `/home/${root}/%2f.png`,
])('rejects a preview path outside the canonical attachment shape: %s', (path) => {
  expect(attachmentImagePath({ ...image, path }, agent)).toBeUndefined();
});
