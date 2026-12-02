import { StrictMode, useRef } from 'react';
import { act, render, screen } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { afterEach, expect, it, vi } from 'vitest';
import { Modal } from '../Modal';
import { Menu } from '../Menu';
import { canRecoverFocusWithin } from '../plate';

afterEach(() => {
  vi.restoreAllMocks();
  vi.useRealTimers();
});

it.each(['removed', 'disabled', 'hidden', 'inert', 'plain'] as const)(
  'uses the persistent fallback when the opener is %s',
  async (unavailable) => {
    const user = userEvent.setup();
    const fallback = vi.fn(() => screen.getByRole('button', { name: 'Search' }));
    const view = render(<button>Opener</button>);
    screen.getByRole('button', { name: 'Opener' }).focus();
    const draw = (open: boolean) => (
      <>
        {open ? (
          <button>Opener</button>
        ) : unavailable === 'plain' ? (
          <span>Opener</span>
        ) : unavailable !== 'removed' ? (
          <button
            disabled={unavailable === 'disabled'}
            hidden={unavailable === 'hidden'}
            inert={unavailable === 'inert'}
          >
            Opener
          </button>
        ) : null}
        <button>Search</button>
        <button>Result</button>
        <Modal
          open={open}
          onClose={vi.fn()}
          title="Confirm"
          focus={{
            initial: 'title',
            returnTo: () => screen.queryByText('Opener'),
            fallback,
          }}
        />
      </>
    );
    view.rerender(draw(true));
    const title = screen.getByRole('heading', { name: 'Confirm' });
    expect(title).toHaveAttribute('tabindex', '-1');
    expect(title).toHaveFocus();
    expect(fallback).not.toHaveBeenCalled();
    view.rerender(draw(false));
    expect(fallback).toHaveBeenCalledOnce();
    expect(screen.getByRole('button', { name: 'Search' })).toHaveFocus();
    await user.tab();
    expect(screen.getByRole('button', { name: 'Result' })).toHaveFocus();
  },
);

it('uses explicit initial focus ahead of the legacy title and marked control', () => {
  const fallback = () => null;
  const view = render(
    <Modal open title="Review" focusTitle onClose={vi.fn()}>
      <input data-initial-focus="true" aria-label="Marked" />
    </Modal>,
  );
  expect(screen.getByRole('heading', { name: 'Review' })).toHaveFocus();
  view.rerender(<Modal open={false} title="Review" onClose={vi.fn()} />);
  view.rerender(
    <Modal
      open
      title="Review"
      focusTitle
      onClose={vi.fn()}
      focus={{ initial: 'first-control', fallback }}
    >
      <input data-initial-focus="true" aria-label="Marked" />
    </Modal>,
  );
  expect(screen.getByRole('button', { name: 'Close' })).toHaveFocus();
});

it('reports an out-of-panel initial target and safely uses the marked control', () => {
  const report = vi.spyOn(console, 'error').mockImplementation(() => {});
  render(<button>Outside</button>);
  render(
    <Modal
      open
      title="Review"
      onClose={vi.fn()}
      focus={{
        initial: () => screen.getByRole('button', { name: 'Outside' }),
        fallback: () => null,
      }}
    >
      <h3 tabIndex={-1} data-initial-focus="true">
        Read first
      </h3>
    </Modal>,
  );
  expect(report).toHaveBeenCalledExactlyOnceWith(
    'A plate initial focus target must be inside its panel.',
  );
  expect(screen.getByRole('heading', { name: 'Read first' })).toHaveFocus();
});

it('reports headless title focus and supports Tab in both directions on an empty dialog', async () => {
  const report = vi.spyOn(console, 'error').mockImplementation(() => {});
  const user = userEvent.setup();
  render(
    <Modal
      open
      headless
      title="Waiting"
      onClose={vi.fn()}
      focus={{ initial: 'title', fallback: () => null }}
    />,
  );
  expect(report).toHaveBeenCalledExactlyOnceWith('A headless Modal has no title focus target.');
  const panel = screen.getByRole('dialog', { name: 'Waiting' });
  expect(panel).toHaveFocus();
  await user.tab();
  expect(panel).toHaveFocus();
  await user.tab({ shift: true });
  expect(panel).toHaveFocus();
});

it.each(['disable', 'remove'] as const)('recovers a focused control on %s', async (change) => {
  function Dialog({ changed }: { changed: boolean }) {
    const initial = useRef<HTMLInputElement>(null);
    return (
      <Modal
        open
        headless
        title="Process"
        onClose={vi.fn()}
        focus={{ initial: () => initial.current, fallback: () => null }}
        recoverFocusOnContentChange
      >
        {(!changed || change === 'disable') && (
          <input aria-label="Title" ref={initial} disabled={changed} />
        )}
        <button>Try again</button>
      </Modal>
    );
  }
  const view = render(<Dialog changed={false} />);
  expect(screen.getByRole('textbox', { name: 'Title' })).toHaveFocus();
  await act(async () => view.rerender(<Dialog changed />));
  expect(screen.getByRole('button', { name: 'Try again' })).toHaveFocus();
});

it('returns at each real close, including a quick Strict Mode reopen, and preserves route focus', () => {
  vi.useFakeTimers();
  const restore = vi.fn(() => screen.queryByRole('button', { name: 'Open' }));
  const draw = (open: boolean) => (
    <StrictMode>
      <button>Open</button>
      <h1 tabIndex={-1}>Destination</h1>
      <Modal
        open={open}
        keepMounted
        title="Review"
        onClose={vi.fn()}
        focus={{ initial: 'title', returnTo: restore, fallback: () => null }}
      />
    </StrictMode>
  );
  const view = render(draw(false));
  const opener = screen.getByRole('button', { name: 'Open' });
  opener.focus();
  view.rerender(draw(true));
  expect(restore).not.toHaveBeenCalled();
  view.rerender(draw(false));
  expect(opener).toHaveFocus();
  expect(restore).toHaveBeenCalledTimes(1);
  view.rerender(draw(true));
  act(() => vi.advanceTimersByTime(200));
  expect(screen.getByRole('heading', { name: 'Review' })).toHaveFocus();
  const destination = screen.getByRole('heading', { name: 'Destination' });
  destination.focus();
  view.rerender(draw(false));
  act(() => vi.advanceTimersByTime(200));
  expect(destination).toHaveFocus();
  expect(restore).toHaveBeenCalledTimes(1);
});

it('disallows an external return target while an underlying modal holds the trap', () => {
  const outside = vi.fn(() => screen.queryByRole('button', { name: 'Outside' }));
  const view = (open: boolean) => (
    <>
      <button>Outside</button>
      <Modal
        open
        title="Underlying"
        onClose={vi.fn()}
        focus={{ initial: 'title', fallback: () => null }}
      />
      <Modal
        open={open}
        title="Above"
        onClose={vi.fn()}
        focus={{ initial: 'title', returnTo: outside, fallback: outside }}
      />
    </>
  );
  const rendered = render(view(false));
  rendered.rerender(view(true));
  expect(screen.getByRole('heading', { name: 'Above' })).toHaveFocus();
  rendered.rerender(view(false));
  expect(screen.getByRole('heading', { name: 'Underlying' })).toHaveFocus();
  expect(document.body.style.overflow).toBe('hidden');
});

it('recognizes a portalled branch as part of its retained modal and retires it with the parent', () => {
  vi.useFakeTimers();
  const draw = (open: boolean) => (
    <Modal open={open} keepMounted title="Review" onClose={vi.fn()}>
      <Menu
        open
        anchor={<button>Options</button>}
        items={[{ id: 'one', label: 'One' }]}
        onSelect={vi.fn()}
        onClose={vi.fn()}
      />
    </Modal>
  );
  const opener = document.createElement('button');
  document.body.append(opener);
  opener.focus();
  try {
    const view = render(draw(true));
    const menu = screen.getByRole('menu');
    expect(canRecoverFocusWithin(menu)).toBe(true);
    expect(canRecoverFocusWithin(opener)).toBe(false);
    view.rerender(draw(false));
    expect(opener).toHaveFocus();
    expect(menu).toHaveAttribute('inert');
    act(() => vi.advanceTimersByTime(200));
    expect(menu).not.toBeInTheDocument();
  } finally {
    opener.remove();
  }
});
