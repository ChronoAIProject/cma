import { act, render, screen } from '@testing-library/react';
import { StrictMode } from 'react';
import { afterEach, expect, it, vi } from 'vitest';
import { AsyncStatus, type AsyncStatusState } from './AsyncStatus';

function statusView(state: AsyncStatusState, eventKey = 'first') {
  return (
    <StrictMode>
      <button>Search</button>
      <AsyncStatus id="search-status" state={state} eventKey={eventKey} />
    </StrictMode>
  );
}

const publish = () => act(() => vi.runOnlyPendingTimers());
afterEach(() => vi.useRealTimers());

it('keeps both regions mounted and publishes only the current outcome', () => {
  vi.useFakeTimers();
  const { rerender } = render(statusView({ kind: 'pending', message: 'Searching' }));
  const status = screen.getByRole('status');
  const alert = screen.getByRole('alert');
  const trigger = screen.getByRole('button', { name: 'Search' });
  trigger.focus();
  expect(status).toBeEmptyDOMElement();
  expect(alert).toBeEmptyDOMElement();
  publish();
  expect(status).toHaveTextContent('Searching');

  rerender(statusView({ kind: 'success', message: '1 result' }));
  publish();
  expect(status).toHaveTextContent('1 result');
  rerender(statusView({ kind: 'error', message: 'Search unavailable' }, 'second'));
  expect(status).toBeEmptyDOMElement();
  publish();
  expect(alert).toHaveTextContent('Search unavailable');
  expect(screen.getByRole('status')).toBe(status);
  expect(screen.getByRole('alert')).toBe(alert);
  expect(trigger).toHaveFocus();

  rerender(statusView({ kind: 'idle' }, 'second'));
  expect(alert).toBeEmptyDOMElement();
});

it('deduplicates rerenders and republishes matching copy for a new event', () => {
  vi.useFakeTimers();
  const empty = { kind: 'empty', message: 'No matching results' } as const;
  const { rerender } = render(statusView(empty));
  const status = screen.getByRole('status');
  publish();
  const message = screen.getByText(empty.message);
  rerender(statusView({ ...empty }));
  expect(screen.getByText(empty.message)).toBe(message);
  rerender(statusView({ ...empty }, 'second'));
  expect(status).toBeEmptyDOMElement();
  publish();
  expect(status).toHaveTextContent(empty.message);
  expect(screen.getByText(empty.message)).not.toBe(message);
});

it('cancels a pending publication when it is superseded or the panel unmounts', () => {
  vi.useFakeTimers();
  const { rerender, unmount } = render(statusView({ kind: 'pending', message: 'Searching' }));
  rerender(statusView({ kind: 'empty', message: 'No results' }, 'second'));
  publish();
  expect(screen.queryByText('Searching')).toBeNull();
  expect(screen.getByRole('status')).toHaveTextContent('No results');
  rerender(statusView({ kind: 'error', message: 'Search unavailable' }));
  unmount();
  expect(vi.getTimerCount()).toBe(0);
});

it('keeps screen-reader-only feedback in the live region', () => {
  vi.useFakeTimers();
  render(
    <AsyncStatus
      id="hidden-status"
      state={{ kind: 'empty', message: 'No results' }}
      eventKey="first"
      presentation="sr-only"
    />,
  );
  publish();
  expect(screen.getByRole('status')).toHaveClass('sr-only');
  expect(screen.getByRole('status')).toHaveTextContent('No results');
});
