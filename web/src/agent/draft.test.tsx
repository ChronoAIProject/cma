import { act, fireEvent, render, renderHook, screen } from '@testing-library/react';
import { afterEach, expect, it, vi } from 'vitest';
import { agentClient } from '../test/agent';
import { Composer } from './Composer';
import { useAgentDraft } from './draft';
import { agentDraftKey, clearDeletedAgentDraft, readAgentDraft } from './draftStorage';
import { retainAgentDraftOwner } from './draftIdentity';

afterEach(() => vi.restoreAllMocks());

it('restores exact unsent text after losing all React state and recreating the client', () => {
  const firstClient = agentClient();
  const first = renderHook(() => useAgentDraft(firstClient, 'draft-owner', 'draft-agent'));
  const text = '  草稿 🧪\n\tUnsent text  \n';
  act(() => first.result.current.setContent(text));
  first.unmount();
  const secondClient = agentClient();
  const second = renderHook(() => useAgentDraft(secondClient, 'draft-owner', 'draft-agent'));
  expect(second.result.current.content).toBe(text);
});

it('evicts the deleted Agent from the draft cache without replacing the open draft', () => {
  const client = agentClient();
  const view = renderHook((id) => useAgentDraft(client, 'owner', id), { initialProps: 'agt_1' });
  act(() => view.result.current.setContent('Deleted Agent draft'));
  view.rerender('agt_2');
  act(() => view.result.current.setContent('Open Agent draft'));

  act(() => clearDeletedAgentDraft('owner', 'agt_1'));

  expect(view.result.current.content).toBe('Open Agent draft');
  expect(readAgentDraft('owner', 'agt_2').content).toBe('Open Agent draft');
  view.rerender('agt_1');
  expect(view.result.current.content).toBe('');
  expect(readAgentDraft('owner', 'agt_1').content).toBe('');
});

it.each([
  ['Original message', ''],
  ['Edited draft', 'Edited draft'],
])('retains only unsaved input across composer remounts: %s', (content, expected) => {
  const client = agentClient();
  let saved: (() => void) | undefined;
  function Surface({ visible }: { visible: boolean }) {
    const draft = useAgentDraft(client, 'owner', 'agt_1');
    return visible ? (
      <Composer
        draft={draft}
        status="ready"
        running={false}
        busy={false}
        inputAvailability={{ allowed: true }}
        onSend={(_message, press) => {
          saved = press.saved;
        }}
        onStop={vi.fn()}
      />
    ) : null;
  }
  const view = render(<Surface visible />);
  const field = screen.getByRole('textbox', { name: 'Message' });
  fireEvent.change(field, { target: { value: 'Original message' } });
  fireEvent.click(screen.getByRole('button', { name: 'Send message' }));
  if (content !== 'Original message') fireEvent.change(field, { target: { value: content } });
  act(() => saved?.());
  expect(screen.getByRole('textbox', { name: 'Message' })).toHaveValue(expected);
  view.rerender(<Surface visible={false} />);
  view.rerender(<Surface visible />);
  expect(screen.getByRole('textbox', { name: 'Message' })).toHaveValue(expected);
});

it.each(['quota', 'denied'])(
  'keeps exact current text and a recovery action on storage %s',
  (failure) => {
    const client = agentClient();
    const hook = renderHook(() => useAgentDraft(client, 'owner', 'agt_1'));
    const set = vi.spyOn(Storage.prototype, 'setItem').mockImplementation(() => {
      throw new DOMException(failure, failure === 'quota' ? 'QuotaExceededError' : 'SecurityError');
    });
    act(() => hook.result.current.setContent('  Keep this text\n草稿  '));
    expect(hook.result.current.content).toBe('  Keep this text\n草稿  ');
    expect(hook.result.current.error).toMatch(/Copy your text/);
    set.mockRestore();
    act(() => hook.result.current.retryStorage?.());
    expect(hook.result.current.error).toBeUndefined();
    expect(readAgentDraft('owner', 'agt_1').content).toBe('  Keep this text\n草稿  ');
  },
);

it.each(['{', '{"version":99}'])(
  'preserves a damaged record and current edits until explicit discard: %s',
  (raw) => {
    const client = agentClient();
    const setup = renderHook(() => useAgentDraft(client, 'owner', 'agt_1'));
    setup.unmount();
    sessionStorage.setItem(agentDraftKey('owner', 'agt_1'), raw);
    const hook = renderHook(() => useAgentDraft(client, 'owner', 'agt_1'));
    expect(hook.result.current.error).toMatch(/could not be recovered/);
    act(() => hook.result.current.setContent('Current text'));
    expect(sessionStorage.getItem(agentDraftKey('owner', 'agt_1'))).toBe(raw);
    expect(hook.result.current.content).toBe('Current text');
    act(() => hook.result.current.discardSaved?.());
    expect(hook.result.current.error).toBeUndefined();
    expect(readAgentDraft('owner', 'agt_1').content).toBe('Current text');
  },
);

it('keeps current edits when recovery of an unreadable draft fails again', () => {
  const client = agentClient();
  const first = renderHook(() => useAgentDraft(client, 'owner', 'agt_1'));
  first.unmount();
  sessionStorage.setItem(agentDraftKey('owner', 'agt_1'), '{');
  const hook = renderHook(() => useAgentDraft(client, 'owner', 'agt_1'));
  act(() => hook.result.current.setContent('Text typed during recovery failure'));
  act(() => hook.result.current.retryStorage?.());
  expect(hook.result.current.content).toBe('Text typed during recovery failure');
  expect(hook.result.current.recoveryBlocked).toBe(true);
});

it('reports an incompatible saved record even when no viewer marker was stored', () => {
  sessionStorage.setItem(agentDraftKey('owner', 'agt_1'), '{"version":0}');
  const client = agentClient();
  const hook = renderHook(() => useAgentDraft(client, 'owner', 'agt_1'));
  expect(hook.result.current.error).toMatch(/could not be recovered/);
  expect(sessionStorage.getItem(agentDraftKey('owner', 'agt_1'))).toBe('{"version":0}');
});

it('preserves same-owner records after a temporary storage identity read failure', () => {
  const client = agentClient();
  const first = renderHook(() => useAgentDraft(client, 'owner', 'agt_1'));
  act(() => first.result.current.setContent('Keep through storage outage'));
  first.unmount();
  const get = vi.spyOn(Storage.prototype, 'getItem').mockImplementation(() => {
    throw new DOMException('Denied', 'SecurityError');
  });
  retainAgentDraftOwner('owner');
  get.mockRestore();
  retainAgentDraftOwner('owner');
  const second = renderHook(() => useAgentDraft(client, 'owner', 'agt_1'));
  expect(second.result.current.content).toBe('Keep through storage outage');
});

it('retries interrupted explicit logout cleanup before the same owner can restore', () => {
  const client = agentClient();
  const first = renderHook(() => useAgentDraft(client, 'owner', 'agt_1'));
  act(() => first.result.current.setContent('Clear on logout'));
  first.unmount();
  const remove = vi.spyOn(Storage.prototype, 'removeItem').mockImplementation(() => {
    throw new DOMException('Denied', 'SecurityError');
  });
  retainAgentDraftOwner();
  remove.mockRestore();
  retainAgentDraftOwner('owner');
  const second = renderHook(() => useAgentDraft(client, 'owner', 'agt_1'));
  expect(second.result.current.content).toBe('');
  expect(sessionStorage.getItem(agentDraftKey('owner', 'agt_1'))).toBeNull();
});
