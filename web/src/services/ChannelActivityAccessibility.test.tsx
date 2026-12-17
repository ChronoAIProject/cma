import { fireEvent, render, screen } from '@testing-library/react';
import { expect, it, vi } from 'vitest';
import { ChannelActivityView } from './ChannelActivity';
import { formatActivityTimestamp, shortActivityEventId } from './ChannelActivityStatus';
import { ChannelReceiptFacts } from './ChannelReceiptFacts';
import type { ActivityConsumer, ActivityPage, ChannelActivityEvent } from './useChannelActivity';

function makeConsumer(overrides: Partial<ActivityConsumer> = {}): ActivityConsumer {
  return {
    consumer_id: 'default',
    display_name: 'default',
    provider: 'cma_codex',
    state: 'produced',
    dispatched_at: '2026-11-22T02:24:02Z',
    accepted_at: '2026-11-22T02:24:03Z',
    produced_at: '2026-11-22T02:25:00Z',
    completed_at: null,
    response_id: 'private-response-id-secret',
    execution_reference: 'exec-private-ref',
    agent_id: 'agt_sample',
    deliveries: [],
    ...overrides,
  };
}

function makeEvent(overrides: Partial<ChannelActivityEvent> = {}): ChannelActivityEvent {
  return {
    event_id: 'demo-event-01',
    kind: 'message',
    source: { type: 'nyxid_relay', platform: 'lark' },
    actor: {
      id: 'ou_private_sender_sentinel',
      display_name: 'Private Sender Name',
      kind: 'human',
    },
    conversation: { id: 'conv-private-01', kind: 'group' },
    occurred_at: '2026-11-22T02:24:00Z',
    received_at: '2026-11-22T02:24:01Z',
    consumers: [makeConsumer()],
    ...overrides,
  };
}

it('shortens long event IDs unless disambiguated and formats valid timestamps', () => {
  expect(shortActivityEventId('demo-event-01')).toBe('demo-event-01');
  expect(shortActivityEventId('550e8400-e29b-41d4-a716-446655440000')).toBe('550e8400');
  expect(shortActivityEventId('550e8400-e29b-41d4-a716-446655440000', true)).toBe(
    '550e8400-e29b-41d4-a716-446655440000',
  );
  expect(shortActivityEventId('event-1-extra-long-identifier')).toBe('event-1');
  expect(formatActivityTimestamp(null)).toBeUndefined();
  expect(formatActivityTimestamp('not-a-timestamp')).toBeUndefined();
  expect(formatActivityTimestamp('2026-11-22T02:24:01Z')).toBeTruthy();
});

it('gives every Event details and Response details toggle a unique, non-sensitive accessible name', () => {
  const sameMinuteTimestamp = '2026-11-22T02:24:01Z';
  const sameProducedTimestamp = '2026-11-22T02:25:00Z';
  const page: ActivityPage = {
    cursor: 'multi-row',
    retention_days: 7,
    limit: 50,
    has_more: false,
    items: [
      makeEvent({
        event_id: '0195c8a4-b2d0-7000-8000-000000000001',
        received_at: sameMinuteTimestamp,
        actor: {
          id: 'ou_private_sender_1',
          display_name: 'Secret Message Sender One',
          kind: 'human',
        },
        consumers: [
          makeConsumer({
            consumer_id: 'default',
            display_name: 'default',
            produced_at: sameProducedTimestamp,
            response_id: 'secret-reply-body-1',
          }),
        ],
      }),
      makeEvent({
        event_id: '0195c8a4-b2d0-7000-8000-000000000002',
        received_at: sameMinuteTimestamp,
        actor: {
          id: 'ou_private_sender_2',
          display_name: 'Secret Message Sender Two',
          kind: 'human',
        },
        consumers: [
          makeConsumer({
            consumer_id: 'default',
            display_name: 'default',
            produced_at: sameProducedTimestamp,
            response_id: 'secret-reply-body-2',
          }),
        ],
      }),
      makeEvent({
        event_id: '550e8400-e29b-41d4-a716-446655440000',
        received_at: '2026-11-22T02:26:15Z',
        consumers: [
          makeConsumer({
            consumer_id: 'default-primary',
            display_name: 'Default',
            produced_at: null,
            dispatched_at: null,
          }),
          makeConsumer({
            consumer_id: 'default-secondary',
            display_name: 'Default',
            produced_at: null,
            dispatched_at: null,
          }),
        ],
      }),
      makeEvent({
        event_id: 'demo-event-04',
        received_at: '2026-11-22T02:27:30Z',
        consumers: [
          makeConsumer({
            consumer_id: 'reviewer',
            display_name: 'Reviewer',
            produced_at: null,
            produced_by: '2026-11-22T02:28:00Z',
          }),
        ],
      }),
    ],
  };

  render(<ChannelActivityView feed={{ page, connection: 'live', retry: vi.fn() }} />);

  const eventSummaries = screen.getAllByText('Event details', { selector: 'summary' });
  const responseSummaries = screen.getAllByText('Response details', { selector: 'summary' });
  expect(eventSummaries).toHaveLength(4);
  expect(responseSummaries).toHaveLength(5);

  const eventLabels = eventSummaries.map((summary) => {
    expect(summary).toHaveTextContent(/^Event details$/);
    const label = summary.getAttribute('aria-label');
    expect(label).toBeTruthy();
    expect(label).toMatch(/^Event details /);
    return label!;
  });
  expect(new Set(eventLabels).size).toBe(eventSummaries.length);

  // Prefix-colliding long IDs fall back to full IDs; unique long UUID shortens to 8 chars; short ID stays intact.
  expect(eventLabels[0]).toContain('event 0195c8a4-b2d0-7000-8000-000000000001');
  expect(eventLabels[1]).toContain('event 0195c8a4-b2d0-7000-8000-000000000002');
  expect(eventLabels[2]).toContain('event 550e8400');
  expect(eventLabels[2]).not.toContain('550e8400-e29b-41d4-a716-446655440000');
  expect(eventLabels[3]).toContain('event demo-event-04');

  const responseLabels = responseSummaries.map((summary) => {
    expect(summary).toHaveTextContent(/^Response details$/);
    const label = summary.getAttribute('aria-label');
    expect(label).toBeTruthy();
    expect(label).toMatch(/^Response details /);
    return label!;
  });
  expect(new Set(responseLabels).size).toBe(responseSummaries.length);

  // Same-display-name consumers on the same event are disambiguated by consumer_id.
  expect(responseLabels[2]).toContain('Default (default-primary), event 550e8400');
  expect(responseLabels[3]).toContain('Default (default-secondary), event 550e8400');

  const allLabels = [...eventLabels, ...responseLabels];
  for (const label of allLabels) {
    expect(label).not.toContain('ou_private_sender');
    expect(label).not.toContain('Secret Message Sender');
    expect(label).not.toContain('Private Sender Name');
    expect(label).not.toContain('secret-reply-body');
    expect(label).not.toContain('private-response-id-secret');
    expect(label).not.toContain('exec-private-ref');
    expect(label).not.toContain('conv-private-01');
  }

  // Opening one disclosure leaves sibling disclosures closed.
  fireEvent.click(eventSummaries[1]!);
  expect(eventSummaries[1]!.parentElement).toHaveAttribute('open');
  expect(eventSummaries[0]!.parentElement).not.toHaveAttribute('open');
  fireEvent.click(responseSummaries[2]!);
  expect(responseSummaries[2]!.parentElement).toHaveAttribute('open');
  expect(responseSummaries[3]!.parentElement).not.toHaveAttribute('open');
});

it('keeps Response details accessible when ChannelReceiptFacts is rendered standalone', () => {
  const { rerender } = render(
    <ChannelReceiptFacts
      consumer={makeConsumer({
        consumer_id: 'helper',
        display_name: 'Sample helper',
        produced_at: null,
        produced_by: null,
        dispatched_at: null,
      })}
    />,
  );
  const summary = screen.getByText('Response details', { selector: 'summary' });
  expect(summary).toHaveAttribute('aria-label', 'Response details for Sample helper');

  rerender(
    <ChannelReceiptFacts
      consumer={makeConsumer({
        consumer_id: 'helper',
        display_name: 'Sample helper',
        produced_at: '2026-11-22T02:25:00Z',
      })}
    />,
  );
  const expectedTime = formatActivityTimestamp('2026-11-22T02:25:00Z');
  expect(screen.getByText('Response details', { selector: 'summary' })).toHaveAttribute(
    'aria-label',
    `Response details for Sample helper, ${expectedTime}`,
  );
});
