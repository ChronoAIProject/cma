import { act, renderHook } from '@testing-library/react';
import { beforeEach, expect, it } from 'vitest';
import { tabStorage } from '../state/persisted';
import { agentClient } from '../test/agent';
import { messageCommands } from './AgentSurface.fixture';
import { attachmentMessage, type DraftAttachment } from './attachments';
import { useAgentDraft } from './draft';
import { readAgentDraft } from './draftStorage';
import { useMessageBox } from './useMessageBox';

beforeEach(() => tabStorage().clear());

const file: DraftAttachment = {
  key: 'budget',
  status: 'ready',
  description: { name: 'budget.txt', size: 13, mediaType: 'text/plain' },
  uploaded: {
    path: `/home/attachments/agt_1/att_${'a'.repeat(64)}/budget.txt`,
    size: 13,
    mediaType: 'text/plain',
  },
};

function open() {
  const client = agentClient();
  let restore!: (text: string) => boolean;
  const messages = messageCommands({
    attachBox: (put) => {
      restore = put;
      return () => {};
    },
  });
  const view = renderHook(() => {
    const draft = useAgentDraft(client, 'alice', 'agt_1');
    return { draft, box: useMessageBox(messages, draft, undefined) };
  });
  const back = (text: string) => {
    let taken = false;
    act(() => {
      taken = restore(text);
    });
    return taken;
  };
  return { back, restore, now: () => view.result.current };
}

it.each(['Look at this', ''])('puts the text "%s" and its file back into the box', (content) => {
  const { back, now } = open();
  expect(now().box).toBe('empty');
  expect(back(attachmentMessage(content, [file]))).toBe(true);
  expect(now().draft.content).toBe(content);
  const { status, description, uploaded } = file;
  expect(now().draft.attachments).toMatchObject([{ status, description, uploaded }]);
  expect(now().box).toBe('in-use');
});

it('saves the text and its file at once, because the page can be gone before it draws', () => {
  const { restore } = open();
  let saved!: ReturnType<typeof readAgentDraft>;
  act(() => {
    restore(attachmentMessage('Look at this', [file]));
    saved = readAgentDraft('alice', 'agt_1');
  });
  expect(saved.content).toBe('Look at this');
  expect(saved.attachments).toMatchObject([{ status: 'ready', description: file.description }]);
});

it.each([
  ['a text', { content: 'Written since', attachments: [] }],
  ['a file', { content: '', attachments: [file] }],
])('leaves a box with %s as it is', (_name, { content, attachments }) => {
  const { back, now } = open();
  act(() => {
    now().draft.setContent(content);
    now().draft.setAttachments(attachments);
  });
  expect(back('Not sent')).toBe(false);
  expect(now().draft).toMatchObject({ content, attachments });
});
