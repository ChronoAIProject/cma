import { fireEvent, render, screen } from '@testing-library/react';
import { expect, it, vi } from 'vitest';
import { v2CommandStatus } from '../api-client/responses-v2/controls-types';
import { QueuedInputOutcomes } from './QueuedInputOutcomes';
import {
  commandOutcome,
  queuedOutcomeText,
  type QueuedInputOutcome,
} from './transport/queuedCommandOutcomes';
import { status } from './transport/queuedReconciliation.fixture';

const outcome = (kind: QueuedInputOutcome['kind'], terminal = true): QueuedInputOutcome => ({
  commandId: 'private-command-id',
  responseId: 'private-response-id',
  kind,
  terminal,
});
const silent = ['waiting', 'starting', 'running', 'completed', 'cancelled', 'delivered'] as const;

it.each(silent)('does not show a second message or notification for %s', (kind) => {
  const { container } = render(
    <QueuedInputOutcomes
      items={[
        { ...outcome(kind, kind === 'completed' || kind === 'cancelled'), input: 'My draft' },
      ]}
      onRefresh={vi.fn()}
    />,
  );
  expect(container).toBeEmptyDOMElement();
  expect(queuedOutcomeText[kind]).toBeUndefined();
});

it('keeps the blocking error visible alongside a cancellation', () => {
  render(
    <QueuedInputOutcomes
      items={[
        { ...outcome('cancelled'), commandId: 'old', input: 'Old text' },
        { ...outcome('setup'), input: 'Blocked input' },
      ]}
      onRefresh={vi.fn()}
    />,
  );
  expect(screen.queryByText('Old text')).not.toBeInTheDocument();
  expect(screen.queryByText(/cancelled messages/i)).not.toBeInTheDocument();
  expect(screen.getByText(queuedOutcomeText.setup)).toBeVisible();
});

it('can dismiss an unresolved notice without a resend or a refresh', () => {
  const refresh = vi.fn();
  const { container } = render(
    <QueuedInputOutcomes items={[outcome('failed')]} onRefresh={refresh} />,
  );
  const message = screen.getByRole('article', { name: 'Previously submitted message' });
  expect(message).toHaveTextContent(queuedOutcomeText.failed);
  expect(screen.queryByText('Previously submitted message')).not.toBeInTheDocument();
  expect(container).not.toHaveTextContent('private-command-id');
  expect(container).not.toHaveTextContent('private-response-id');
  fireEvent.click(screen.getByRole('button', { name: 'Dismiss message notice' }));
  expect(container).toBeEmptyDOMElement();
  expect(refresh).not.toHaveBeenCalled();
});

it('keeps a separate blocking issue visible when a notice is dismissed', () => {
  render(
    <QueuedInputOutcomes
      items={[
        { ...outcome('failed'), input: 'Earlier message' },
        { ...outcome('setup'), commandId: 'other' },
      ]}
      onRefresh={vi.fn()}
    />,
  );
  fireEvent.click(screen.getByRole('button', { name: 'Dismiss message notice' }));
  expect(screen.queryByText('Earlier message')).not.toBeInTheDocument();
  expect(screen.getByText(queuedOutcomeText.setup)).toBeVisible();
});

it('lets a user restore an unsent message after an explicit failure before write', () => {
  const result = commandOutcome(
    v2CommandStatus({
      ...status(1, 'expired'),
      failure: 'runtime_unavailable',
      delivery: 'pre_write_failed',
      turn_sequence: 1,
    }),
  );
  const restore = vi.fn();
  render(
    <QueuedInputOutcomes
      items={[{ ...outcome('failed'), ...result, input: 'Keep this text' }]}
      onRestore={restore}
      onRefresh={vi.fn()}
    />,
  );
  fireEvent.click(screen.getByRole('button', { name: 'Restore to draft' }));
  expect(restore).toHaveBeenCalledExactlyOnceWith('Keep this text');
});

it.each(['unknown', 'review', 'expired', 'uncertain', 'access', 'setup'] as const)(
  'renders safe %s wording without identifiers or write actions',
  (kind) => {
    const refresh = vi.fn();
    const { container } = render(
      <QueuedInputOutcomes items={[outcome(kind)]} onRefresh={refresh} />,
    );
    expect(screen.getByText(queuedOutcomeText[kind])).toBeVisible();
    expect(screen.getByText('Previously submitted message')).toBeVisible();
    expect(container).not.toHaveTextContent('private-command-id');
    expect(container).not.toHaveTextContent('private-response-id');
    expect(screen.queryByRole('button')).not.toBeInTheDocument();
  },
);
it('refreshes unknown status without resubmitting or editing its retained text', () => {
  const refresh = vi.fn();
  render(
    <QueuedInputOutcomes
      items={[{ ...outcome('unknown', false), input: 'Retained instruction' }]}
      onRefresh={refresh}
    />,
  );
  expect(screen.getByRole('article', { name: 'You' })).toHaveTextContent('Retained instruction');
  fireEvent.click(screen.getByRole('button', { name: 'Refresh status' }));
  expect(refresh).toHaveBeenCalledOnce();
  expect(screen.getAllByRole('button')).toHaveLength(1);
});
it('claims before-start expiry only when delivery is absent and keeps execution uncertainty explicit', () => {
  const expired = status(1, 'expired');
  expect(commandOutcome(v2CommandStatus(expired))).toEqual({ kind: 'expired', terminal: true });
  expect(
    commandOutcome(v2CommandStatus({ ...expired, turn_sequence: 1, delivery: 'dispatch_fenced' }))
      .kind,
  ).toBe('failed');
  expect(
    commandOutcome(
      v2CommandStatus({
        ...expired,
        failure: 'runtime_lost',
        turn_sequence: 1,
        delivery: 'runtime_lost',
      }),
    ).kind,
  ).toBe('uncertain');
});

it('preserves literal cancellation wording in owner content when access needs attention', () => {
  render(
    <QueuedInputOutcomes
      items={[{ ...outcome('access'), input: 'Message cancelled.' }, outcome('cancelled')]}
      onRefresh={vi.fn()}
    />,
  );
  expect(screen.getAllByText('Message cancelled.')).toHaveLength(1);
  expect(screen.getByRole('article', { name: 'You' })).toHaveTextContent('Message cancelled.');
  expect(screen.getByText(queuedOutcomeText.access)).toBeVisible();
});
