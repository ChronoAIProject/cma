import { act, cleanup, renderHook, waitFor } from '@testing-library/react';
import { StrictMode, type ReactNode } from 'react';
import { afterEach, expect, it, vi } from 'vitest';
import { legacyTaskDraftStorageKey, taskDraftStorageKey, useTaskDraft } from './taskDraft';

const owner = 'owner';
const prompt = '<strong>Read this</strong> [paper](https://example.org/paper)';

function strict({ children }: { readonly children: ReactNode }) {
  return <StrictMode>{children}</StrictMode>;
}

afterEach(() => {
  cleanup();
  vi.restoreAllMocks();
  sessionStorage.clear();
});

it('seeds rendered and current text in Strict Mode without writing on mount', () => {
  const write = vi.spyOn(Storage.prototype, 'setItem');
  const remove = vi.spyOn(Storage.prototype, 'removeItem');
  const { result } = renderHook(() => useTaskDraft(owner, undefined, undefined, false, prompt), {
    wrapper: strict,
  });

  expect(result.current.text).toBe(prompt);
  expect(write).not.toHaveBeenCalled();
  expect(remove).not.toHaveBeenCalled();

  act(() => {
    expect(result.current.persist()).toBeDefined();
  });
  expect(JSON.parse(sessionStorage.getItem(taskDraftStorageKey(owner)) ?? '{}')).toMatchObject({
    text: prompt,
  });
});

it.each([
  { text: 'My saved task' },
  { text: '', revision: 'edited-then-cleared' },
  { text: '', repositoryUrl: 'https://example.org/repository' },
  { text: '', machineIncluded: true },
  { text: '', recoverable: [{ id: 'saved', draft: { text: 'Recoverable text' } }] },
])('preserves a saved draft with %j', async (draft) => {
  const key = taskDraftStorageKey(owner);
  const saved = JSON.stringify({ version: 3, legacyObserved: null, recoverable: [], ...draft });
  sessionStorage.setItem(key, saved);

  const { result } = renderHook(() => useTaskDraft(owner, undefined, undefined, false, prompt));

  expect(result.current.text).toBe(draft.text);
  if (draft.text || draft.repositoryUrl || draft.machineIncluded) {
    await waitFor(() => expect(result.current.revision).toEqual(expect.any(String)));
    expect(JSON.parse(sessionStorage.getItem(key) ?? '{}')).toMatchObject(draft);
  } else {
    expect(sessionStorage.getItem(key)).toBe(saved);
  }
});

it('does not mix the prefill into a legacy draft migration', () => {
  sessionStorage.setItem(
    legacyTaskDraftStorageKey(owner),
    JSON.stringify({ version: 2, text: 'Legacy text' }),
  );

  const { result } = renderHook(() => useTaskDraft(owner, undefined, undefined, false, prompt));

  expect(result.current.text).toBe('Legacy text');
  expect(JSON.parse(sessionStorage.getItem(taskDraftStorageKey(owner)) ?? '{}')).toMatchObject({
    text: 'Legacy text',
  });
});

it.each([
  [undefined, undefined, undefined],
  [owner, 'workspace', undefined],
  [owner, undefined, 'sandbox'],
])('does not seed a draft for owner %s, workspace %s, sandbox %s', (viewer, workspace, sandbox) => {
  const { result } = renderHook(() => useTaskDraft(viewer, workspace, sandbox, false, prompt));

  expect(result.current.text).toBe('');
  expect(sessionStorage.length).toBe(0);
});
