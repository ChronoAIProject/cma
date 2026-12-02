import { StrictMode } from 'react';
import { act, render, screen, within } from '@testing-library/react';
import { destroyAnnouncer } from '@react-aria/live-announcer';
import { afterEach, beforeEach, expect, it, vi } from 'vitest';
import { AsyncStatus } from './AsyncStatus';

beforeEach(() => vi.useFakeTimers());
afterEach(() => {
  destroyAnnouncer();
  vi.clearAllTimers();
  vi.useRealTimers();
});

function flushAnnouncements() {
  act(() => vi.advanceTimersByTime(100));
}

function channel(priority: 'polite' | 'assertive') {
  const region = document.querySelector<HTMLElement>(
    `[data-live-announcer] [aria-live="${priority}"]`,
  );
  if (!region) throw new Error('Missing shared announcement channel');
  return within(region);
}

it('keeps a named status region mounted while rich content changes', () => {
  const view = render(<AsyncStatus as="p" live="polite" aria-label="Copy result" />);
  const region = screen.getByRole('status', { name: 'Copy result' });
  view.rerender(
    <AsyncStatus as="p" live="polite" aria-label="Copy result">
      <strong>Copied</strong>
    </AsyncStatus>,
  );
  expect(screen.getByRole('status', { name: 'Copy result' })).toBe(region);
  expect(region).toHaveTextContent('Copied');
  expect(region).toHaveAttribute('aria-live', 'polite');
  flushAnnouncements();
  expect(document.querySelector('[data-live-announcer]')).not.toBeInTheDocument();
});

it('shares a single announcer, with polite loading and empty messages and assertive errors', () => {
  const view = render(
    <StrictMode>
      <AsyncStatus kind="loading" message="Loading items" />
      <AsyncStatus kind="empty" message="No records" />
    </StrictMode>,
  );
  flushAnnouncements();
  expect(document.querySelectorAll('[data-live-announcer]')).toHaveLength(1);
  expect(channel('polite').getByText('Loading items', { exact: true })).toBeInTheDocument();
  expect(channel('polite').getByText('No records', { exact: true })).toBeInTheDocument();
  expect(screen.queryByRole('status')).not.toBeInTheDocument();
  view.rerender(
    <StrictMode>
      <AsyncStatus kind="error" message="Read failed" />
      <AsyncStatus kind="empty" message="No records" />
    </StrictMode>,
  );
  flushAnnouncements();
  expect(channel('assertive').getByText('Read failed', { exact: true })).toBeInTheDocument();
  expect(channel('polite').getAllByText('No records', { exact: true })).toHaveLength(1);
});

it('does not announce an abandoned or hidden request', () => {
  const view = render(<AsyncStatus kind="loading" message="Abandoned request" />);
  view.rerender(
    <div hidden>
      <AsyncStatus kind="error" message="Hidden error" />
    </div>,
  );
  flushAnnouncements();
  expect(document.querySelector('[data-live-announcer]')).not.toBeInTheDocument();
});

it('keeps a text announcement readable after its source unmounts, then expires it', () => {
  const view = render(<AsyncStatus kind="empty" message="No records" />);
  flushAnnouncements();
  view.unmount();
  expect(channel('polite').queryByRole('img')).not.toBeInTheDocument();
  expect(channel('polite').getByText('No records', { exact: true })).toBeInTheDocument();
  act(() => vi.advanceTimersByTime(7000));
  expect(channel('polite').queryByText('No records', { exact: true })).not.toBeInTheDocument();
});

it('announces refresh and completion once while a separate operation remains pending', () => {
  const view = render(
    <>
      <AsyncStatus kind="refresh" message="Refreshing records" />
      <AsyncStatus kind="loading" message="Loading report" />
    </>,
  );
  flushAnnouncements();
  expect(channel('polite').getAllByText('Refreshing records', { exact: true })).toHaveLength(1);
  view.rerender(
    <>
      <AsyncStatus kind="complete" message="Records refreshed" />
      <AsyncStatus kind="loading" message="Loading report" />
    </>,
  );
  flushAnnouncements();
  expect(channel('polite').getAllByText('Records refreshed', { exact: true })).toHaveLength(1);
  expect(channel('polite').getAllByText('Loading report', { exact: true })).toHaveLength(1);
  view.rerender(
    <>
      <AsyncStatus kind="complete" message="Records refreshed" />
      <AsyncStatus kind="loading" message="Loading report" />
    </>,
  );
  flushAnnouncements();
  expect(channel('polite').getAllByText('Records refreshed', { exact: true })).toHaveLength(1);
  expect(channel('polite').getAllByText('Loading report', { exact: true })).toHaveLength(1);
});

it.each(['empty', 'error'] as const)(
  'reannounces identical %s text only for a new settled revision',
  (kind) => {
    const priority = kind === 'error' ? 'assertive' : 'polite';
    const view = render(<AsyncStatus kind={kind} message="Same outcome" revision={1} />);
    flushAnnouncements();
    const first = channel(priority).getByText('Same outcome', { exact: true });
    view.rerender(<AsyncStatus kind={kind} message="Same outcome" revision={1} />);
    flushAnnouncements();
    expect(channel(priority).getByText('Same outcome', { exact: true })).toBe(first);
    view.rerender(<AsyncStatus kind={kind} message="Same outcome" revision={2} />);
    flushAnnouncements();
    const repeated = channel(priority).getAllByText('Same outcome', { exact: true });
    expect(repeated).toHaveLength(2);
    expect(repeated[0]).toBe(first);
    view.rerender(
      <div hidden>
        <AsyncStatus kind={kind} message="Hidden outcome" revision={3} />
      </div>,
    );
    flushAnnouncements();
    expect(
      channel(priority).queryByText('Hidden outcome', { exact: true }),
    ).not.toBeInTheDocument();
  },
);
