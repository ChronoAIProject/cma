import { act, fireEvent, render, screen } from '@testing-library/react';
import { afterEach, beforeEach, expect, it, vi } from 'vitest';
import { deferred } from '../data/testing/deferred.test-support';
import { RetryButton } from './RetryButton';

const button = () => screen.getByRole('button', { name: 'Try again: Sandbox' });
const tick = (ms: number) => act(() => vi.advanceTimersByTimeAsync(ms));

beforeEach(() => vi.useFakeTimers({ now: Date.UTC(2026, 0, 2, 3, 4, 0) }));
afterEach(() => vi.useRealTimers());

it('is ready at once when the server stated no time', () => {
  const onRetry = vi.fn();
  render(<RetryButton subject="Sandbox" onRetry={onRetry} />);
  expect(button()).toBeEnabled();
  expect(button()).not.toHaveAttribute('aria-disabled');
  expect(button()).not.toHaveAccessibleDescription();
  fireEvent.click(button());
  expect(onRetry).toHaveBeenCalledOnce();
});

it('waits until the time the server stated, says so, and keeps focus', async () => {
  const onRetry = vi.fn();
  render(<RetryButton subject="Sandbox" onRetry={onRetry} retryAt={Date.now() + 5_000} />);
  act(() => button().focus());
  expect(button()).toHaveAttribute('aria-disabled', 'true');
  expect(button()).toHaveAccessibleDescription(/^Available after .*03:04:05 UTC\.$/);
  await tick(4_999);
  fireEvent.click(button());
  expect(onRetry).not.toHaveBeenCalled();

  await tick(1);
  expect(button()).not.toHaveAttribute('aria-disabled');
  expect(button()).not.toHaveAccessibleDescription();
  expect(button()).toHaveFocus();
  fireEvent.click(button());
  expect(onRetry).toHaveBeenCalledOnce();
});

it('waits again when a new refusal states a later time', async () => {
  const props = { subject: 'Sandbox', onRetry: vi.fn() };
  const { rerender } = render(<RetryButton {...props} retryAt={Date.now() + 1_000} />);
  await tick(1_000);
  expect(button()).not.toHaveAttribute('aria-disabled');
  rerender(<RetryButton {...props} retryAt={Date.now() + 1_000} />);
  expect(button()).toHaveAttribute('aria-disabled', 'true');
});

it('runs one attempt at a time and announces only an attempt by the user', async () => {
  const attempt = deferred<boolean>();
  const onRetry = vi.fn(() => attempt.promise);
  render(<RetryButton subject="Sandbox" onRetry={onRetry} />);
  expect(screen.getByRole('status')).toBeEmptyDOMElement();
  act(() => button().focus());
  fireEvent.click(button());
  fireEvent.click(button());
  expect(onRetry).toHaveBeenCalledOnce();
  expect(button()).toHaveAttribute('aria-disabled', 'true');
  expect(screen.getByRole('status')).toHaveTextContent('In progress…');

  await act(async () => attempt.resolve(false));
  expect(button()).not.toHaveAttribute('aria-disabled');
  expect(button()).toHaveFocus();
  expect(screen.getByRole('status')).toBeEmptyDOMElement();
});

it('carries another label for another kind of attempt', () => {
  render(<RetryButton subject="Sandbox" label="Check status" onRetry={vi.fn()} />);
  expect(screen.getByRole('button', { name: 'Check status: Sandbox' })).toHaveTextContent(
    'Check status',
  );
});
