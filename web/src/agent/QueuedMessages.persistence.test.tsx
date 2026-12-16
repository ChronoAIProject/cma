import { act, fireEvent, render, screen, within } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { beforeEach, expect, it, vi } from 'vitest';
import { requestNavigation } from '../routing/navigationGuard';
import {
  clearAgentDrafts,
  draftCountLimit,
  queuedDraftKey,
  readQueuedDrafts,
  saveAgentDraft,
  writeQueuedDraft,
} from '../state/agentDrafts';
import { clearSignedOutTab } from '../auth/tabRecovery';
import { splitAttachmentMessage } from './attachments';
import { QueuedMessages } from './QueuedMessages';

const scope = { owner: 'owner', agentId: 'agt_one', canUse: () => true };
const item = { responseId: 'resp_one', commandId: 'cmd_one', revision: 1, input: 'Original' };
const draft = (content: string) => ({
  content,
  keptFiles: [],
  attachments: [],
  revision: crypto.randomUUID(),
});

beforeEach(() => sessionStorage.clear());

function draw(onEdit = vi.fn(), items = [item]) {
  return <QueuedMessages items={items} draftScope={scope} onEdit={onEdit} onRemove={vi.fn()} />;
}

async function typeEdit(text: string) {
  await userEvent.click(screen.getByRole('button', { name: 'Edit queued message content' }));
  fireEvent.change(screen.getByRole('textbox', { name: 'Queued message' }), {
    target: { value: text },
  });
}

it('keeps both edits of the same queued message after remount and dismisses only one', async () => {
  const first = render(draw());
  await typeEdit('  第一份\n  ');
  expect(readQueuedDrafts(scope).drafts[0]?.value.content).toBe('  第一份\n  ');
  first.unmount();

  const second = render(draw());
  expect(screen.queryByRole('textbox', { name: 'Queued message' })).toBeNull();
  await typeEdit('Second edit');
  second.unmount();

  render(draw());
  const cards = await screen.findAllByRole('region', { name: 'Retained message draft' });
  expect(new Set(cards.map((card) => within(card).getByRole('region').textContent))).toEqual(
    new Set(['  第一份\n  ', 'Second edit']),
  );
  const firstCard = cards.find((card) => card.textContent?.includes('第一份'))!;
  await userEvent.click(within(firstCard).getByRole('button', { name: 'Dismiss' }));
  expect(readQueuedDrafts(scope).drafts.map(({ value }) => value.content)).toEqual(['Second edit']);
  expect(screen.getAllByRole('region', { name: 'Retained message draft' })).toHaveLength(1);
});

it('keeps the draft copyable and guards navigation when the shared store is full', async () => {
  for (let index = 0; index < draftCountLimit; index++)
    saveAgentDraft(scope.owner, `agt_${index}`, draft('Existing draft'));
  render(draw());
  await typeEdit('Keep this text');
  const field = screen.getByRole('textbox', { name: 'Queued message' });
  expect(field).toHaveValue('Keep this text');
  const copy = vi.fn().mockResolvedValue(undefined);
  Object.defineProperty(navigator, 'clipboard', { configurable: true, value: { writeText: copy } });
  const copyButton = await screen.findByRole('button', { name: 'Copy draft' });
  await act(async () => fireEvent.click(copyButton));
  expect(copy).toHaveBeenCalledExactlyOnceWith('Keep this text');
  const leave = vi.fn();
  act(() => requestNavigation({ url: '/agents/agt_other', state: null }, leave));
  expect(leave).not.toHaveBeenCalled();
  await userEvent.click(screen.getByRole('button', { name: 'Stay' }));
  expect(field).toHaveValue('Keep this text');
  const reload = new Event('beforeunload', { cancelable: true });
  expect(window.dispatchEvent(reload)).toBe(false);
  expect(sessionStorage.length).toBe(draftCountLimit);
});

it('clears a confirmed Save and keeps a refused edit in storage', async () => {
  const update = vi.fn().mockResolvedValueOnce(false).mockResolvedValueOnce(true);
  render(draw(update));
  await typeEdit('Save this edit');
  await userEvent.click(screen.getByRole('button', { name: 'Save' }));
  await screen.findByRole('alert');
  expect(readQueuedDrafts(scope).drafts).toHaveLength(1);
  await userEvent.click(screen.getByRole('button', { name: 'Save' }));
  expect(readQueuedDrafts(scope).drafts).toEqual([]);
});

it('rejects stale Dismiss, scopes Agent cleanup, and honors sign-out', () => {
  const other = { ...scope, agentId: 'agt_other' };
  const key = queuedDraftKey(scope, item.responseId, item.commandId);
  const previous = draft('Previous');
  const current = draft('Current');
  writeQueuedDraft(scope, key, undefined, previous);
  writeQueuedDraft(scope, key, previous.revision, current);
  const otherKey = queuedDraftKey(other, item.responseId, item.commandId);
  writeQueuedDraft(other, otherKey, undefined, draft('Other'));
  expect(() => writeQueuedDraft(scope, key, previous.revision)).toThrow();
  expect(readQueuedDrafts(scope).drafts[0]?.value).toEqual(current);
  clearAgentDrafts(scope.owner, scope.agentId);
  expect(readQueuedDrafts(scope).drafts).toEqual([]);
  expect(readQueuedDrafts(other).drafts).toHaveLength(1);
  clearSignedOutTab();
  expect(readQueuedDrafts(other).drafts).toEqual([]);
});

it('copies existing and completed attachments after reload and identifies unfinished ones', async () => {
  const file = {
    id: `att_${'a'.repeat(64)}`,
    agentId: scope.agentId,
    name: 'report.txt',
    path: `/home/attachments/${scope.agentId}/att_${'a'.repeat(64)}/report.txt`,
    mediaType: 'text/plain',
    size: 4,
    sha256: 'a'.repeat(64),
  };
  const existing = {
    name: 'notes.txt',
    path: '/home/attachments/notes.txt',
    media_type: 'text/plain',
    size_bytes: 5,
  };
  const description = { name: 'unfinished.txt', size: 4, mediaType: 'text/plain' };
  const key = queuedDraftKey(scope, item.responseId, item.commandId);
  writeQueuedDraft(scope, key, undefined, {
    ...draft('Keep these files'),
    keptFiles: [existing],
    attachments: [
      {
        key: 'ready',
        description: { ...description, name: file.name },
        status: 'ready',
        uploaded: file,
      },
      { key: 'pending', description, status: 'reselect' },
    ],
  });
  const copy = vi.fn().mockResolvedValue(undefined);
  Object.defineProperty(navigator, 'clipboard', { configurable: true, value: { writeText: copy } });
  render(draw(vi.fn(), []));
  await screen.findByText(/Unfinished uploads are not included/);
  await act(async () => fireEvent.click(screen.getByRole('button', { name: 'Copy draft' })));
  expect(splitAttachmentMessage(copy.mock.calls[0]?.[0])?.files).toEqual([
    existing,
    { name: file.name, path: file.path, media_type: file.mediaType, size_bytes: file.size },
  ]);
});
