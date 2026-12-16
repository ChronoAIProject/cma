import { render, screen, within } from '@testing-library/react';
import type { Launch, LaunchStep, LaunchStepStatus } from '@cma/client';
import { describe, expect, it } from 'vitest';
import { PUBLIC_RECORD } from '../test/public';
import { LaunchProgress } from './LaunchProgress';

const setupSteps: LaunchStep[] = (
  ['signing_in', 'checking_requirements', 'sandbox', 'workspace', 'agent'] as const
).map((key) => ({ key, status: 'completed', safe_detail: '' }));
const prepared: Launch = { ...PUBLIC_RECORD, state: 'message_pending', steps: setupSteps };
const rows = () =>
  within(screen.getByRole('list', { name: 'Agent provisioning progress' })).getAllByRole(
    'listitem',
  );

describe('three provisioning phases', () => {
  it('waits for durable Agent startup before completing runtime setup and key access', () => {
    const starting: Launch = {
      ...prepared,
      state: 'agent_pending',
      steps: setupSteps.map((step) =>
        step.key === 'agent' ? { ...step, status: 'running' } : step,
      ),
    };
    const { rerender } = render(<LaunchProgress record={starting} />);
    expect(screen.queryByRole('region', { name: 'Signing you in' })).not.toBeInTheDocument();
    expect(screen.queryByRole('region', { name: 'Account connections' })).not.toBeInTheDocument();
    expect(rows()).toHaveLength(3);
    expect(rows().map((row) => within(row).getByRole('heading').textContent)).toEqual([
      'Sandbox',
      'Workspace & agent',
      'Agent permissions',
    ]);
    expect(rows()[0]).toHaveTextContent('Done');
    expect(rows()[1]).toHaveTextContent('In progress');
    expect(rows()[1]).toHaveAttribute('aria-current', 'step');
    expect(rows()[2]).toHaveTextContent('Waiting');
    rerender(<LaunchProgress record={prepared} />);
    rows().forEach((row) => {
      expect(row).toHaveTextContent('Done');
      expect(row).not.toHaveAttribute('aria-current');
    });
  });

  it('keeps meaningful details without repeating the state next to each resource', () => {
    render(
      <LaunchProgress
        record={{
          ...prepared,
          steps: [
            { key: 'sandbox', status: 'completed', safe_detail: 'Sandbox is ready' },
            { key: 'workspace', status: 'completed', safe_detail: 'Workspace is ready' },
            { key: 'agent', status: 'retryable', safe_detail: 'Launch work will be retried' },
          ],
        }}
      />,
    );
    expect(rows()[0]).not.toHaveTextContent('Sandbox is ready');
    expect(rows()[1]).not.toHaveTextContent('Workspace is ready');
    expect(rows()[1]).toHaveTextContent('CMA will try this step again.');
  });

  it.each(['sandbox', 'workspace', 'agent', 'checking_requirements'] as const)(
    'does not invent key readiness for a sparse historical record missing %s evidence',
    (missing) => {
      render(
        <LaunchProgress
          record={{
            ...prepared,
            state: 'ready',
            steps: setupSteps.filter((step) => step.key !== missing),
          }}
        />,
      );
      expect(rows()[2]).toHaveTextContent('Waiting');
      expect(rows()[2]).not.toHaveTextContent('Done');
    },
  );

  it.each(['created', 'reused'] as const)(
    'shows completed setup for %s resources when no optional message is needed',
    (state) => {
      render(
        <LaunchProgress
          record={{
            ...prepared,
            state: 'ready',
            resolution: {
              sandbox: { state, id: 'sb_ready' },
              workspace: { state, id: 'ws_ready' },
              agent: { state, id: 'agt_ready' },
              choice_required: false,
            },
            first_message: 'completed',
            steps: [
              ...setupSteps,
              {
                key: 'first_message',
                status: 'completed',
                safe_detail:
                  state === 'reused' ? 'Existing conversation preserved' : 'No first message',
              },
            ],
          }}
        />,
      );
      rows().forEach((row) => expect(row).toHaveTextContent('Done'));
      expect(screen.getByRole('region', { name: 'First message' })).toHaveTextContent(
        state === 'reused' ? 'Existing conversation preserved' : 'No first message',
      );
    },
  );

  it('does not treat connected services and a skipped message as prepared resources', () => {
    render(
      <LaunchProgress
        record={{
          ...PUBLIC_RECORD,
          first_message: 'completed',
          steps: [
            ...setupSteps.filter((step) =>
              ['signing_in', 'checking_requirements'].includes(step.key),
            ),
            { key: 'first_message', status: 'completed', safe_detail: 'No first message' },
          ],
        }}
      />,
    );
    rows().forEach((row) => expect(row).toHaveTextContent('Waiting'));
  });

  it.each(['signing_in', 'checking_requirements'] as const)(
    'keeps a failed %s prerequisite separate from unallocated resources',
    (key) => {
      render(
        <LaunchProgress
          record={{
            ...PUBLIC_RECORD,
            state: 'failed_terminal',
            steps: [
              { key, status: 'failed', safe_detail: 'Please sign in and check your accounts.' },
            ],
          }}
        />,
      );
      rows().forEach((row) => expect(row).toHaveTextContent('Waiting'));
      expect(screen.getByRole('region')).toHaveTextContent("Didn't work");
      expect(screen.getByRole('region')).toHaveTextContent(
        'Please sign in and check your accounts.',
      );
    },
  );

  it.each([
    ['queued', 'running', 'In progress', 'Waiting for the first message'],
    ['dispatch_fenced', 'retryable', 'Waiting', 'First-message delivery will be retried'],
    ['recovery_required', 'blocked', 'Needs you', 'First-message delivery needs review'],
    ['failed', 'failed', "Didn't work", 'The first message could not be delivered'],
  ] satisfies [Launch['first_message'], LaunchStepStatus, string, string][])(
    'keeps %s first-message status outside completed provisioning phases',
    (firstMessage, status, label, detail) => {
      render(
        <LaunchProgress
          record={{
            ...prepared,
            first_message: firstMessage,
            blocked_reason:
              firstMessage === 'recovery_required' ? { type: 'recovery_required' } : undefined,
            steps: [...setupSteps, { key: 'first_message', status, safe_detail: detail }],
          }}
        />,
      );
      rows().forEach((row) => {
        expect(row).toHaveTextContent('Done');
        expect(row).not.toHaveTextContent("Didn't work");
      });
      const message = screen.getByRole('region', { name: 'First message' });
      expect(message).toHaveTextContent(label);
      expect(message).toHaveTextContent(detail);
      expect(message.closest('ol')).toBeNull();
    },
  );
});

describe('state dots', () => {
  const dot = (element: HTMLElement) =>
    element.querySelector('.statedot')?.getAttribute('data-state');
  const word = (element: HTMLElement) => element.querySelector('.public-step__state');

  it('pairs a completed step with a decorative check and a visible word', () => {
    render(<LaunchProgress record={prepared} />);
    const row = rows()[0]!;
    expect(row.querySelector('.public-step__icon[aria-hidden="true"] svg')).toBeInTheDocument();
    expect(word(row)).toHaveTextContent('Done');
  });

  it.each([
    ['running', 'ongoing', 'In progress', null],
    ['pending', 'neutral', 'Waiting', null],
    ['retryable', 'neutral', 'Waiting', null],
    ['failed', 'error', "Didn't work", 'error'],
  ] satisfies [LaunchStepStatus, string, string, string | null][])(
    'draws a %s step with the %s dot beside its word',
    (status, state, label, tone) => {
      render(
        <LaunchProgress
          record={{ ...PUBLIC_RECORD, steps: [{ key: 'sandbox', status, safe_detail: '' }] }}
        />,
      );
      const row = rows()[0]!;
      expect(dot(row)).toBe(state);
      expect(word(row)).toHaveTextContent(label);
      expect(word(row)?.getAttribute('data-tone')).toBe(tone);
      expect(row.querySelector('.landing__character')).toBeNull();
    },
  );

  it('marks a step that needs the visitor with the warning dot and ink', () => {
    render(
      <LaunchProgress
        record={{
          ...PUBLIC_RECORD,
          blocked_reason: { type: 'recovery_required' },
          steps: [{ key: 'signing_in', status: 'blocked', safe_detail: '' }],
        }}
      />,
    );
    const notice = screen.getByRole('region', { name: 'Signing you in' });
    expect(dot(notice)).toBe('warning');
    expect(word(notice)).toHaveTextContent('Needs you');
    expect(word(notice)).toHaveAttribute('data-tone', 'warning');
  });
});
