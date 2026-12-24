import { ApiError, ProtocolError, TransportError } from '@cma/client';
import { act, fireEvent, render, screen } from '@testing-library/react';
import { useState, type ComponentProps } from 'react';
import { beforeEach, expect, it, vi } from 'vitest';
import { ReadView } from './ReadView';

type Reading = ComponentProps<typeof ReadView<string>>['reading'];

const refresh = vi.fn<Reading['refresh']>();
beforeEach(() => refresh.mockReset().mockResolvedValue(true));

const down = new ApiError(503, 'store: connection refused');
const ready = (more: { fresh?: boolean; problem?: { error: Error; retryAt?: number } } = {}) =>
  ({ state: 'ready', value: 'Research box', fresh: true, refresh, ...more }) as const;
const failed = (error: Error = down, retryAt?: number) =>
  ({ state: 'failed', problem: { error, retryAt }, refresh }) as const;
const refused = (status: 401 | 403 | 404 | 410, message = 'store detail') =>
  ({ state: 'refused', status, error: new ApiError(status, message), refresh }) as const;

/** Content with a state of its own, to notice when it is mounted again. */
function Content({ value, fresh }: { value: string; fresh: boolean }) {
  const [draft, setDraft] = useState('');
  return (
    <>
      <p>{value}</p>
      <input aria-label="Draft" value={draft} onChange={(event) => setDraft(event.target.value)} />
      <button disabled={!fresh}>Rename</button>
    </>
  );
}

function show(first: Reading) {
  const view = (reading: Reading) => (
    <ReadView reading={reading} what="Sandbox">
      {(value, fresh) => <Content value={value} fresh={fresh} />}
    </ReadView>
  );
  const { rerender } = render(view(first));
  return (next: Reading) => rerender(view(next));
}

const content = () => screen.queryByText('Research box');
const retry = () => screen.queryByRole('button', { name: 'Try again: Sandbox' });

it('names what is loading', () => {
  show({ state: 'loading', refresh });
  expect(screen.getByRole('status', { name: 'Loading Sandbox' })).toBeInTheDocument();
  expect(retry()).not.toBeInTheDocument();
});

it('shows only the content of a fresh value', () => {
  show(ready());
  expect(content()).toBeInTheDocument();
  expect(screen.getByRole('button', { name: 'Rename' })).toBeEnabled();
  expect(screen.queryByRole('status')).not.toBeInTheDocument();
  expect(screen.queryByRole('alert')).not.toBeInTheDocument();
  expect(retry()).not.toBeInTheDocument();
});

it('tells the content when its value is not fresh', () => {
  show(ready({ fresh: false }));
  expect(screen.getByRole('button', { name: 'Rename' })).toBeDisabled();
});

it.each([
  [401, 'Sign in again to see the Sandbox.', /Reload the page to sign in again/],
  [403, 'Your account cannot open the Sandbox.', /Ask the owner for access/],
  [404, 'The Sandbox could not be found.', /may have been deleted/],
  [410, 'The Sandbox can no longer be opened.', /was deleted or has expired/],
] as const)('replaces the content by the reason of a %i', (status, title, reason) => {
  const update = show(ready());
  update(refused(status, 'Ask the owner for access.'));
  const alert = screen.getByRole('alert');
  expect(alert).toHaveTextContent(title);
  expect(alert).toHaveTextContent(reason);
  expect(content()).not.toBeInTheDocument();
  // Asking again cannot help, and nothing asks for focus that was elsewhere.
  expect(retry()).not.toBeInTheDocument();
  expect(alert).not.toHaveFocus();
});

it('explains a first read that failed and tries again at once', () => {
  show(failed());
  const alert = screen.getByRole('alert');
  expect(alert).toHaveTextContent('The Sandbox could not be loaded.');
  expect(alert).toHaveTextContent('CMA had a problem on its side. Try again in a moment.');
  expect(alert).not.toHaveTextContent('connection refused');
  fireEvent.click(retry()!);
  expect(refresh).toHaveBeenCalledOnce();
});

it.each([
  ['lost connection', new TransportError('ECONNRESET'), 'CMA could not be reached.'],
  ['protocol fault', new ProtocolError('items[0].id'), 'an answer that this page cannot use.'],
  ['defect', new TypeError('x is undefined'), 'an answer that this page cannot use.'],
])('puts a %s into words', (_, error, words) => {
  show(failed(error));
  expect(screen.getByRole('alert')).toHaveTextContent(words);
  expect(screen.getByRole('alert')).not.toHaveTextContent(error.message);
});

it.each([
  ['the first read', failed(down, Date.UTC(2100, 0, 1, 3, 4, 5))],
  ['a refresh', ready({ problem: { error: down, retryAt: Date.UTC(2100, 0, 1, 3, 4, 5) } })],
])('names only the time that the server stated for %s', (_, reading) => {
  show(reading);
  expect(screen.getByText(/Try again after .*03:04:05 UTC/)).toBeInTheDocument();
  expect(screen.queryByText(/in a moment/i)).not.toBeInTheDocument();
  expect(retry()).toHaveAttribute('aria-disabled', 'true');
  fireEvent.click(retry()!);
  expect(refresh).not.toHaveBeenCalled();
});

it('keeps the content and its state when a refresh fails and recovers', () => {
  const update = show(ready());
  fireEvent.change(screen.getByLabelText('Draft'), { target: { value: 'typed' } });
  update(ready({ fresh: false, problem: { error: down } }));
  expect(content()).toBeInTheDocument();
  const note = screen.getByText(/^The Sandbox could not be refreshed\./);
  expect(note).toHaveRole('status');
  // Below the content, so that nothing above it moves.
  expect(content()!.compareDocumentPosition(note)).toBe(Node.DOCUMENT_POSITION_FOLLOWING);
  expect(retry()).toBeEnabled();

  update(ready());
  expect(screen.getByLabelText('Draft')).toHaveValue('typed');
  expect(retry()).not.toBeInTheDocument();
  expect(document.body).toHaveFocus();
});

it.each([
  ['the first read', failed()],
  ['a refresh', ready({ fresh: false, problem: { error: down } })],
])('keeps keyboard focus in place when %s recovers', (_, reading) => {
  const update = show(reading);
  act(() => retry()!.focus());
  update(ready());
  expect(screen.getByText('The Sandbox loaded.')).toHaveFocus();
  act(() => screen.getByLabelText('Draft').focus());
  expect(screen.queryByText('The Sandbox loaded.')).not.toBeInTheDocument();

  // A later failure that recovers by itself does not take focus.
  act(() => screen.getByLabelText('Draft').blur());
  update(ready({ problem: { error: down } }));
  update(ready());
  expect(document.body).toHaveFocus();
});

it('moves keyboard focus from the retry button to a refusal', () => {
  const update = show(failed());
  act(() => retry()!.focus());
  update(refused(404));
  expect(screen.getByRole('alert')).toHaveFocus();
});

it('says the same reason again only after an attempt by the user', async () => {
  refresh.mockResolvedValue(false);
  const update = show(failed());
  const reason = () => screen.getByText(/^CMA had a problem/);
  const first = reason();
  update(failed(new ApiError(503, 'another outage')));
  expect(reason()).toBe(first);
  await act(async () => fireEvent.click(retry()!));
  expect(reason()).not.toBe(first);
});
