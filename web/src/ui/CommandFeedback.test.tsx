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

it('keeps the focus when only a person can end the question, and after that', () => {
  const restart = vi.fn(nothing);
  const { rerender } = render(<CommandFeedback command={{ ...uncertain, repeat: nothing }} />);
  const button = screen.getByRole('button', { name: 'Try again: New Workspace' });
  act(() => button.focus());
  rerender(<CommandFeedback command={{ ...uncertain, restart }} />);
  expect(screen.getAllByRole('button')).toEqual([button]);
  expect(button).toHaveAccessibleName('Start again: New Workspace');
  expect(button).toHaveFocus();
  fireEvent.click(button);
  expect(restart).toHaveBeenCalledOnce();

  rerender(<CommandFeedback command={{ subject, state: 'idle', message: 'You can start.' }} />);
  expect(screen.getByRole('status')).toHaveTextContent('You can start.');
  expect(screen.getByRole('status')).toHaveFocus();
  expect(screen.queryByRole('button')).not.toBeInTheDocument();
});

it('holds the button until the time that the server stated', () => {
  render(
    <CommandFeedback command={{ ...uncertain, check: nothing, retryAt: Date.now() + 60_000 }} />,
  );
  expect(screen.getByRole('button')).toHaveAttribute('aria-disabled', 'true');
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
