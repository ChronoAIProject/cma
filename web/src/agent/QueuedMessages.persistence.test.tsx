import {
  act,
  fireEvent,
  render,
  renderHook,
  screen,
  waitFor,
  within,
} from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { beforeEach, expect, it, vi } from 'vitest';
import type { AuthorizedRead } from '../data/authorizedTypes';
import type { AgentAccessValue } from '../resources/agentAccess';
import { useDraftAccess } from './useDraftAccess';
import { requestNavigation } from '../routing/navigationGuard';
import {
  agentDraftKey,
  clearAgentDrafts,
  draftCountLimit,
  queuedDraftKey,
  readAgentDraft,
  readQueuedDrafts,
  saveAgentDraft,
  writeQueuedDraft,
} from '../state/agentDrafts';
import { readLegacyDrafts } from '../state/legacyDrafts';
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

it('keeps the draft copyable and guards navigation when the queued draft budget is full', async () => {
  const other = { ...scope, agentId: 'agt_other' };
  for (let index = 0; index < draftCountLimit; index++)
    writeQueuedDraft(
      other,
      queuedDraftKey(other, item.responseId, item.commandId),
      undefined,
      draft('Existing draft'),
    );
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

it('reserves the composer budget when six queued edits are kept', () => {
  for (let index = 0; index < draftCountLimit; index++) {
    const key = queuedDraftKey(scope, item.responseId, item.commandId);
    writeQueuedDraft(scope, key, undefined, draft('Keep this edit'));
  }
  saveAgentDraft(scope.owner, scope.agentId, draft('Keep the composer too'));
  expect(readAgentDraft(scope.owner, scope.agentId).content).toBe('Keep the composer too');
  expect(readQueuedDrafts(scope).drafts).toHaveLength(draftCountLimit);
});

it('hides both draft types until access-loss cleanup succeeds', async () => {
  const { owner, agentId } = scope;
  const storageKey = agentDraftKey(owner, agentId);
  const key = queuedDraftKey(scope, item.responseId, item.commandId);
  const other = { ...scope, agentId: 'agt_other' };
  saveAgentDraft(owner, agentId, draft('Private composer'));
  writeQueuedDraft(scope, key, undefined, draft('Private edit'));
  saveAgentDraft(owner, other.agentId, draft('Other composer'));
  writeQueuedDraft(
    other,
    queuedDraftKey(other, item.responseId, item.commandId),
    undefined,
    draft('Other edit'),
  );
  const remove = Storage.prototype.removeItem;
  const failure = vi.spyOn(Storage.prototype, 'removeItem').mockImplementation(function (
    this: Storage,
    name,
  ) {
    if (name === storageKey) throw new Error('Unavailable');
    remove.call(this, name);
  });
  const denied = { status: 'error', message: 'Access lost' } as const;
  const granted = {
    status: 'ready',
    value: { detail: { id: agentId } as AgentAccessValue['detail'] },
  } as const;
  try {
    const access = renderHook(({ read }) => useDraftAccess(owner, agentId, read, false), {
      initialProps: { read: denied as AuthorizedRead<AgentAccessValue> },
    });
    access.rerender({ read: granted });
    expect(sessionStorage.getItem(storageKey)).not.toBeNull();
    expect(readAgentDraft(owner, agentId).content).toBe('');
    expect(readQueuedDrafts(scope).drafts).toEqual([]);
    expect(readLegacyDrafts(owner, sessionStorage)[storageKey]).toBeUndefined();
    await act(async () => render(draw(vi.fn(), [])));
    expect(screen.queryByText('Private edit')).toBeNull();
    failure.mockRestore();
    const remaining = await waitFor(() => {
      expect(sessionStorage.getItem(storageKey)).toBeNull();
      return readQueuedDrafts(scope).drafts;
    });
    expect(remaining).toEqual([]);
    expect(readAgentDraft(owner, agentId).content).toBe('');
    expect(readAgentDraft(owner, other.agentId).content).toBe('Other composer');
    expect(readQueuedDrafts(other).drafts).toHaveLength(1);
  } finally {
    failure.mockRestore();
  }
});

it('removes the previously saved edit when the user empties it after a refused write', async () => {
  const view = render(draw());
  await typeEdit('Saved edit');
  const field = screen.getByRole('textbox', { name: 'Queued message' });
  const refuse = vi.spyOn(Storage.prototype, 'setItem').mockImplementation(() => {
    throw new Error('Storage full');
  });
  try {
    fireEvent.change(field, { target: { value: 'Unsaved replacement' } });
    await screen.findByText('Draft not saved');
    fireEvent.change(field, { target: { value: '' } });
  } finally {
    refuse.mockRestore();
  }
  view.unmount();
  render(draw());
  expect(readQueuedDrafts(scope).drafts).toEqual([]);
  expect(screen.queryByText('Saved edit')).toBeNull();
});
