import { act, fireEvent, render, screen } from '@testing-library/react';
import { expect, it, vi } from 'vitest';
import { CommandFeedback } from './CommandFeedback';

const subject = 'New Workspace';
const uncertain = { subject, state: 'uncertain', message: 'It is not clear.' } as const;
const nothing = () => {};

it('shows nothing before there is a result', () => {
  const { container, rerender } = render(<CommandFeedback command={{ subject, state: 'idle' }} />);
  expect(container).toBeEmptyDOMElement();
  rerender(<CommandFeedback command={{ subject, state: 'sending' }} />);
  expect(container).toBeEmptyDOMElement();
  rerender(<CommandFeedback command={{ subject, state: 'done' }} />);
  expect(container).toBeEmptyDOMElement();
});

it('explains a refusal and leaves the next command to the page', () => {
  render(<CommandFeedback command={{ subject, state: 'refused', message: 'It is full.' }} />);
  expect(screen.getByRole('alert')).toHaveTextContent('It is full.');
  expect(screen.queryByRole('button')).not.toBeInTheDocument();
});

it('offers to look, and only that, while the result is unknown', () => {
  const check = vi.fn();
  const { rerender } = render(<CommandFeedback command={{ ...uncertain, check }} />);
  const button = screen.getByRole('button', { name: 'Check status: New Workspace' });
  expect(screen.getAllByRole('button')).toEqual([button]);
  act(() => button.focus());
  fireEvent.click(button);
  rerender(<CommandFeedback command={{ ...uncertain, check, working: true }} />);
  fireEvent.click(button);
  expect(check).toHaveBeenCalledOnce();
  expect(button).toHaveFocus();

  rerender(
    <CommandFeedback command={{ subject, state: 'done', message: 'The Workspace was created.' }} />,
  );
  // The button is gone, so the result takes its focus.
  expect(screen.getByRole('status')).toHaveTextContent('The Workspace was created.');
  expect(screen.getByRole('status')).toHaveFocus();
});

it('calls a repeated request by another name than a look, and keeps the focus', () => {
  const [check, repeat] = [vi.fn(nothing), vi.fn(nothing)];
  const { rerender } = render(<CommandFeedback command={{ ...uncertain, check }} />);
  const button = screen.getByRole('button', { name: 'Check status: New Workspace' });
  act(() => button.focus());
  rerender(<CommandFeedback command={{ ...uncertain, repeat }} />);
  expect(button).toHaveAccessibleName('Try again: New Workspace');
  expect(button).toHaveFocus();
  fireEvent.click(button);
  expect(repeat).toHaveBeenCalledOnce();
  expect(check).not.toHaveBeenCalled();
});

it('gives "Start again" a button of its own, and the message takes the focus', () => {
  const restart = vi.fn(nothing);
  const { rerender } = render(<CommandFeedback command={{ ...uncertain, repeat: nothing }} />);
  const repeat = screen.getByRole('button', { name: 'Try again: New Workspace' });
  act(() => repeat.focus());
  rerender(<CommandFeedback command={{ ...uncertain, restart }} />);
  // A second press or a held key that was meant for the earlier button reaches nothing.
  expect(repeat).not.toBeInTheDocument();
  fireEvent.click(repeat);
  expect(restart).not.toHaveBeenCalled();
  expect(screen.getByRole('alert')).toHaveFocus();
  const button = screen.getByRole('button', { name: 'Start again: New Workspace' });
  act(() => button.focus());
  fireEvent.click(button);
  expect(restart).toHaveBeenCalledOnce();

  rerender(<CommandFeedback command={{ subject, state: 'idle', message: 'You can start.' }} />);
  expect(screen.getByRole('status')).toHaveTextContent('You can start.');
  expect(screen.getByRole('status')).toHaveFocus();
  expect(screen.queryByRole('button')).not.toBeInTheDocument();
});

it('shows "Start again" beside the safe answer, which stands first', () => {
  const [check, restart] = [vi.fn(nothing), vi.fn(nothing)];
  const { rerender } = render(<CommandFeedback command={{ ...uncertain, check }} />);
  const safe = screen.getByRole('button', { name: 'Check status: New Workspace' });
  act(() => safe.focus());
  rerender(<CommandFeedback command={{ ...uncertain, check, restart }} />);
  const quiet = screen.getByRole('button', { name: 'Start again: New Workspace' });
  expect(screen.getAllByRole('button')).toEqual([safe, quiet]);
  expect(safe).toHaveFocus();
  fireEvent.click(quiet);
  expect(restart).toHaveBeenCalledOnce();
  expect(check).not.toHaveBeenCalled();

  for (const reason of [{ working: true }, { held: true }]) {
    rerender(<CommandFeedback command={{ ...uncertain, check, restart, ...reason }} />);
    for (const button of [safe, quiet]) {
      expect(button).toHaveAttribute('aria-disabled', 'true');
      fireEvent.click(button);
    }
  }
  expect(restart).toHaveBeenCalledOnce();
  expect(check).not.toHaveBeenCalled();
});

it('holds only the safe answer until the time that the server stated', () => {
  const retryAt = Date.now() + 60_000;
  const command = { ...uncertain, check: nothing, restart: nothing, retryAt };
  render(<CommandFeedback command={command} />);
  const button = (name: string) => screen.getByRole('button', { name: `${name}: New Workspace` });
  expect(button('Check status')).toHaveAttribute('aria-disabled', 'true');
  // It sends nothing, so it has nothing to wait for.
  expect(button('Start again')).not.toHaveAttribute('aria-disabled');
});

it('does not take the focus when a page opens on an old question', () => {
  render(<CommandFeedback command={{ ...uncertain, check: nothing }} />);
  expect(document.body).toHaveFocus();
});

it('takes the focus if the refused form had to come back first', () => {
  render(<CommandFeedback command={{ subject, state: 'refused', message: 'It is full.' }} />);
  expect(screen.getByRole('alert')).toHaveFocus();
});

it('takes the focus from a button that is disabled together with the message', () => {
  const page = (command: Parameters<typeof CommandFeedback>[0]['command']) => (
    <>
      <CommandFeedback command={command} />
      <button disabled={command.state === 'uncertain'}>Send</button>
    </>
  );
  const { rerender } = render(page({ subject, state: 'sending' }));
  act(() => screen.getByRole('button', { name: 'Send' }).focus());
  rerender(page({ ...uncertain, check: nothing }));
  expect(screen.getByRole('alert')).toHaveFocus();
});

it('leaves the focus on a button that can still be used', () => {
  const page = (command: Parameters<typeof CommandFeedback>[0]['command']) => (
    <>
      <CommandFeedback command={command} />
      <button>Send</button>
    </>
  );
  const { rerender } = render(page({ subject, state: 'sending' }));
  const button = screen.getByRole('button', { name: 'Send' });
  act(() => button.focus());
  rerender(page({ subject, state: 'refused', message: 'It is full.' }));
  expect(button).toHaveFocus();
});

it('lets a person take a result away, but not an open question', async () => {
  vi.useFakeTimers({ now: 0 });
  const onDismiss = vi.fn();
  const show = (command: Parameters<typeof CommandFeedback>[0]['command']) => (
    <CommandFeedback command={command} onDismiss={onDismiss} />
  );
  const name = 'Dismiss: New Workspace';
  const { rerender } = render(show({ subject, state: 'done', message: 'It was created.' }));
  fireEvent.click(screen.getByRole('button', { name }));
  expect(onDismiss).toHaveBeenCalledOnce();

  rerender(show({ ...uncertain, check: nothing }));
  expect(screen.queryByRole('button', { name })).not.toBeInTheDocument();
  // Until the time that the server stated, the page keeps its button back for this reason.
  rerender(show({ subject, state: 'refused', message: 'It is full.', retryAt: 1_000 }));
  expect(screen.queryByRole('button', { name })).not.toBeInTheDocument();
  await act(() => vi.advanceTimersByTimeAsync(1_000));
  expect(screen.getByRole('button', { name })).toBeEnabled();
  vi.useRealTimers();
});
