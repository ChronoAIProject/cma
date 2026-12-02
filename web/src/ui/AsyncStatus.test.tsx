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
  expect(channel('polite').getByRole('img', { name: 'Loading items' })).toBeInTheDocument();
  expect(channel('polite').getByRole('img', { name: 'No records' })).toBeInTheDocument();
  expect(screen.queryByRole('status')).not.toBeInTheDocument();
  view.rerender(
    <StrictMode>
      <AsyncStatus kind="error" message="Read failed" />
      <AsyncStatus kind="empty" message="No records" />
    </StrictMode>,
  );
  flushAnnouncements();
  expect(channel('assertive').getByRole('img', { name: 'Read failed' })).toBeInTheDocument();
  expect(channel('polite').queryByRole('img', { name: 'Loading items' })).not.toBeInTheDocument();
  expect(channel('polite').getAllByRole('img', { name: 'No records' })).toHaveLength(1);
});

it('does not announce an abandoned or hidden request, or retain its accessible message', () => {
  const view = render(<AsyncStatus kind="loading" message="Abandoned request" />);
  view.rerender(
    <div hidden>
      <AsyncStatus kind="error" message="Hidden error" />
    </div>,
  );
  flushAnnouncements();
  expect(document.querySelector('[data-live-announcer]')).not.toBeInTheDocument();
  view.rerender(<AsyncStatus kind="empty" message="No records" />);
  flushAnnouncements();
  expect(channel('polite').getByRole('img', { name: 'No records' })).toBeInTheDocument();
  view.unmount();
  expect(channel('polite').queryByRole('img', { name: 'No records' })).not.toBeInTheDocument();
});

it('announces refresh and completion once while a separate operation remains pending', () => {
  const view = render(
    <>
      <AsyncStatus kind="refresh" message="Refreshing records" />
      <AsyncStatus kind="loading" message="Loading report" />
    </>,
  );
  flushAnnouncements();
  expect(channel('polite').getAllByRole('img', { name: 'Refreshing records' })).toHaveLength(1);
  view.rerender(
    <>
      <AsyncStatus kind="complete" message="Records refreshed" />
      <AsyncStatus kind="loading" message="Loading report" />
    </>,
  );
  flushAnnouncements();
  expect(channel('polite').getAllByRole('img', { name: 'Records refreshed' })).toHaveLength(1);
  expect(channel('polite').getAllByRole('img', { name: 'Loading report' })).toHaveLength(1);
  expect(
    channel('polite').queryByRole('img', { name: 'Refreshing records' }),
  ).not.toBeInTheDocument();
  view.rerender(
    <>
      <AsyncStatus kind="complete" message="Records refreshed" />
      <AsyncStatus kind="loading" message="Loading report" />
    </>,
  );
  flushAnnouncements();
  expect(channel('polite').getAllByRole('img', { name: 'Records refreshed' })).toHaveLength(1);
  expect(channel('polite').getAllByRole('img', { name: 'Loading report' })).toHaveLength(1);
});

it.each(['empty', 'error'] as const)(
  'reannounces identical %s text only for a new settled revision',
  (kind) => {
    const priority = kind === 'error' ? 'assertive' : 'polite';
    const view = render(<AsyncStatus kind={kind} message="Same outcome" revision={1} />);
    flushAnnouncements();
    const first = channel(priority).getByRole('img', { name: 'Same outcome' });
    view.rerender(<AsyncStatus kind={kind} message="Same outcome" revision={1} />);
    flushAnnouncements();
    expect(channel(priority).getByRole('img', { name: 'Same outcome' })).toBe(first);
    view.rerender(<AsyncStatus kind={kind} message="Same outcome" revision={2} />);
    flushAnnouncements();
    expect(channel(priority).getByRole('img', { name: 'Same outcome' })).not.toBe(first);
    view.rerender(
      <div hidden>
        <AsyncStatus kind={kind} message="Hidden outcome" revision={3} />
      </div>,
    );
    flushAnnouncements();
    expect(
      channel(priority).queryByRole('img', { name: 'Hidden outcome' }),
    ).not.toBeInTheDocument();
  },
);
