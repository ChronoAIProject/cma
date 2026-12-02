import { act, cleanup, fireEvent, render, screen } from '@testing-library/react';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { needsNavigationConfirmation, releaseNavigationGuard } from '../../routing/navigationGuard';
import { createDraftsStore } from '../../state/drafts';
import { clearPersistedOnSignOut } from '../../state/persisted';
import { Form } from '../Form';
import { FoundationExample } from './formFoundation.fixture';
import { formDraftDefaults } from './useFormDraft';

const scope = 'form:example-form';
const other = { url: '/elsewhere', state: null };

beforeEach(() => sessionStorage.clear());
afterEach(() => {
  cleanup();
  releaseNavigationGuard();
  clearPersistedOnSignOut();
  vi.restoreAllMocks();
  vi.useRealTimers();
});

describe('Form', () => {
  it('focuses the first visible, enabled error inside the form after a failed attempt', () => {
    const example = (invalidSubmit?: number) => (
      <>
        <input aria-label="Outside" aria-invalid />
        <Form aria-label="Example" invalidSubmit={invalidSubmit}>
          <div hidden>
            <input aria-label="Hidden" aria-invalid />
          </div>
          <input aria-label="Disabled" aria-invalid disabled />
          <input aria-label="First error" aria-invalid />
          <input aria-label="Second error" aria-invalid />
        </Form>
      </>
    );
    const { rerender } = render(example());
    expect(screen.getByRole('form', { name: 'Example' }).tagName).toBe('FORM');
    expect(screen.getByLabelText('First error')).not.toHaveFocus();
    rerender(example(1));
    expect(screen.getByLabelText('First error')).toHaveFocus();
  });
});

describe('useFormDraft', () => {
  it('debounces projected values and flushes a final edit at page hide', () => {
    vi.useFakeTimers();
    const store = createDraftsStore('owner-a');
    render(<FoundationExample store={store} debounceMs={300} />);
    fireEvent.change(screen.getByLabelText('Name'), { target: { value: 'First edit' } });
    act(() => vi.advanceTimersByTime(200));
    fireEvent.change(screen.getByLabelText('Name'), { target: { value: 'Latest edit' } });
    fireEvent.change(screen.getByLabelText('Private value'), {
      target: { value: 'Only in memory' },
    });
    act(() => vi.advanceTimersByTime(299));
    expect(store.getState().byScope[scope]).toBeUndefined();
    act(() => vi.advanceTimersByTime(1));
    expect(JSON.parse(store.getState().byScope[scope] ?? '{}')).toEqual({
      name: 'Latest edit',
      summary: '',
    });
    fireEvent.change(screen.getByLabelText('Summary'), { target: { value: 'Unload edit' } });
    fireEvent(window, new Event('pagehide'));
    expect(store.getState().byScope[scope]).toContain('Unload edit');
  });

  it('asks before SPA navigation or reload only after a dirty edit', () => {
    const store = createDraftsStore('owner-a');
    render(<FoundationExample store={store} />);
    expect(needsNavigationConfirmation(other)).toBe(false);
    const initialUnload = new Event('beforeunload', { cancelable: true });
    fireEvent(window, initialUnload);
    expect(initialUnload.defaultPrevented).toBe(false);

    fireEvent.change(screen.getByLabelText('Name'), { target: { value: 'Dirty edit' } });
    expect(needsNavigationConfirmation(other)).toBe(true);
    expect(needsNavigationConfirmation({ url: location.href + '#field', state: null })).toBe(false);
    const dirtyUnload = new Event('beforeunload', { cancelable: true });
    fireEvent(window, dirtyUnload);
    expect(dirtyUnload.defaultPrevented).toBe(true);

    fireEvent.click(screen.getByRole('button', { name: 'Navigate' }));
    expect(screen.getByRole('dialog', { name: 'Leave without saving?' })).toBeVisible();
    fireEvent.click(screen.getByRole('button', { name: 'Stay' }));
    expect(screen.queryByText('Navigated')).not.toBeInTheDocument();
    fireEvent.click(screen.getByRole('button', { name: 'Navigate' }));
    fireEvent.click(screen.getByRole('button', { name: 'Leave without saving' }));
    expect(screen.getByText('Navigated')).toBeVisible();
    expect(store.getState().byScope[scope]).toContain('Dirty edit');
  });

  it('restores defaults and clears the queued save after a successful submit', async () => {
    const store = createDraftsStore('owner-a');
    store.getState().save(scope, JSON.stringify({ name: 'Saved name', summary: 'Saved summary' }));
    const { unmount } = render(<FoundationExample store={store} />);
    expect(screen.getByLabelText('Name')).toHaveValue('Saved name');
    expect(needsNavigationConfirmation(other)).toBe(false);
    fireEvent.change(screen.getByLabelText('Summary'), { target: { value: 'New summary' } });
    fireEvent.click(screen.getByRole('button', { name: 'Save' }));
    expect(await screen.findByText('Submitted')).toBeVisible();
    expect(needsNavigationConfirmation(other)).toBe(false);
    unmount();
    expect(store.getState().byScope[scope]).toBeUndefined();
  });

  it('keeps initial values when a draft is malformed', () => {
    const store = createDraftsStore('owner-a');
    const warn = vi.spyOn(console, 'warn').mockImplementation(() => {});
    store.getState().save(scope, '{}');
    const initial = { name: 'Original' };
    expect(
      formDraftDefaults(store, 'example-form', initial, () => {
        throw new Error('Missing form field');
      }),
    ).toEqual(initial);
    expect(store.getState().byScope[scope]).toBe('{}');
    expect(warn).toHaveBeenCalledOnce();
  });
});
