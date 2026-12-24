import { act, cleanup, fireEvent, screen, within } from '@testing-library/react';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import {
  needsNavigationConfirmation,
  releaseNavigationGuard,
  requestNavigation,
} from '../../routing/navigationGuard';
import { createDraftsStore } from '../../state/drafts';
import { clearPersistedOnSignOut } from '../../state/persisted';
import { Form } from '../Form';
import { FoundationExample } from './formFoundation.fixture';
import { formDraftDefaults } from './useFormDraft';
import { renderInRouter as render } from '../../test/router';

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
          <div aria-disabled="true">
            <input aria-label="Disabled group field" aria-invalid />
          </div>
          <input aria-label="Semantically disabled" aria-invalid aria-disabled="true" />
          <input aria-label="First error" aria-invalid aria-disabled="false" />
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

function pair(store: ReturnType<typeof createDraftsStore>, scopes: readonly string[]) {
  return scopes.map((key) => (
    <section key={key} aria-label={key}>
      <FoundationExample store={store} scope={key} debounceMs={60_000} />
    </section>
  ));
}

const editor = (key: string) => within(screen.getByRole('region', { name: key }));
function edit(key: string) {
  fireEvent.change(editor(key).getByLabelText('Name'), { target: { value: `Draft ${key}` } });
  fireEvent.change(editor(key).getByLabelText('Summary'), { target: { value: 'Summary' } });
}

it.each([
  ['Discard', 'first', 'second'],
  ['Save', 'second', 'first'],
  ['unmount', 'first', 'second'],
  ['unmount', 'second', 'first'],
])('keeps the other dirty form protected on %s of %s', async (action, changed, remaining) => {
  const store = createDraftsStore('owner-a');
  const view = render(pair(store, ['first', 'second']));
  edit('first');
  edit('second');
  expect(needsNavigationConfirmation(other)).toBe(true);
  if (action === 'unmount') {
    view.rerender(pair(store, [remaining]));
  } else {
    const form = editor(changed);
    await act(async () => fireEvent.click(form.getByRole('button', { name: action })));
    if (action === 'Save') expect(form.getByText('Submitted')).toBeVisible();
    expect(store.getState().byScope[`form:${changed}`]).toBeUndefined();
  }
  expect(editor(remaining).getByLabelText('Name')).toHaveValue(`Draft ${remaining}`);
  fireEvent.click(editor(remaining).getByRole('button', { name: 'Navigate' }));
  expect(screen.getAllByRole('dialog')).toHaveLength(1);
});

it('prompts once, keeps both drafts on Stay, and flushes both before Leave proceeds once', () => {
  const store = createDraftsStore('owner-a');
  render(pair(store, ['first', 'second']));
  edit('first');
  edit('second');
  const proceed = vi.fn(() => {
    expect(store.getState().byScope['form:first']).toContain('Draft first');
    expect(store.getState().byScope['form:second']).toContain('Draft second');
  });
  const later = vi.fn();
  act(() => {
    requestNavigation(other, proceed);
    requestNavigation({ url: '/different', state: null }, later);
  });
  expect(screen.getAllByRole('dialog')).toHaveLength(1);
  fireEvent.click(screen.getByRole('button', { name: 'Stay' }));
  expect(proceed).not.toHaveBeenCalled();
  expect(store.getState().byScope).toEqual({});
  expect(editor('first').getByLabelText('Name')).toHaveValue('Draft first');
  expect(editor('second').getByLabelText('Name')).toHaveValue('Draft second');
  act(() => requestNavigation(other, proceed));
  fireEvent.click(screen.getByRole('button', { name: 'Leave without saving' }));
  expect(proceed).toHaveBeenCalledOnce();
  expect(later).not.toHaveBeenCalled();
});

it('cancels the old confirmation on scope change and releases all guards on sign-out', () => {
  const store = createDraftsStore('owner-a');
  const view = render(pair(store, ['first', 'second']));
  edit('first');
  edit('second');
  const navigate = vi.fn();
  act(() => requestNavigation(other, navigate));
  expect(screen.getAllByRole('dialog')).toHaveLength(1);
  view.rerender(pair(store, ['first', 'replacement']));
  expect(screen.queryByRole('dialog')).not.toBeInTheDocument();
  expect(needsNavigationConfirmation(other)).toBe(true);
  expect(store.getState().byScope['form:second']).toContain('Draft second');
  expect(editor('replacement').getByLabelText('Name')).toHaveValue('');
  act(() => requestNavigation(other, navigate));
  act(() => {
    releaseNavigationGuard();
    clearPersistedOnSignOut();
  });
  view.unmount();
  expect(navigate).not.toHaveBeenCalled();
  expect(needsNavigationConfirmation(other)).toBe(false);
  expect(sessionStorage.getItem('cma:drafts:user:owner-a')).toBeNull();
});
