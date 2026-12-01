import type { ReactNode } from 'react';
import { QuotedContextSummary } from './QuotedContextSummary';
import { Presence } from '../ui/Presence';
import { IconCheckOutline16 } from '../ui/icons';
import './ChannelActivity.css';
import {
  useChannelActivity,
  type ActivityConsumer,
  type ActivityPage,
  type ChannelActivityEvent,
  type ChannelActivityFeed,
} from './useChannelActivity';
import { activityActor, activityLabel } from './channelActivityLabels';
import {
  ActivityConnection,
  ActivityTimestamp,
  formatActivityTimestamp,
  shortActivityEventId,
} from './ChannelActivityStatus';
import { ChannelReceiptFacts } from './ChannelReceiptFacts';

function resolveEventShortIds(items: readonly ChannelActivityEvent[]): string[] {
  const candidates = items.map((event) => shortActivityEventId(event.event_id));
  const candidateCounts = new Map<string, number>();
  for (const candidate of candidates) {
    candidateCounts.set(candidate, (candidateCounts.get(candidate) ?? 0) + 1);
  }
  const resolved = items.map((event, index) => {
    const candidate = candidates[index]!;
    return shortActivityEventId(event.event_id, (candidateCounts.get(candidate) ?? 0) > 1);
  });
  const resolvedCounts = new Map<string, number>();
  for (const id of resolved) {
    resolvedCounts.set(id, (resolvedCounts.get(id) ?? 0) + 1);
  }
  return resolved.map((id, index) => {
    if (!id) return `#${index + 1}`;
    return (resolvedCounts.get(id) ?? 0) > 1 ? `${id} #${index + 1}` : id;
  });
}

function resolveConsumerDisambiguators(
  consumers: readonly ActivityConsumer[],
): (string | undefined)[] {
  const names = consumers.map((consumer) => consumer.display_name?.trim() || consumer.consumer_id);
  const nameCounts = new Map<string, number>();
  for (const name of names) {
    nameCounts.set(name, (nameCounts.get(name) ?? 0) + 1);
  }
  const qualified = consumers.map((consumer, index) => {
    const name = names[index]!;
    if ((nameCounts.get(name) ?? 0) <= 1) return undefined;
    return consumer.consumer_id && consumer.consumer_id !== name
      ? consumer.consumer_id
      : `#${index + 1}`;
  });
  const labels = consumers.map((_consumer, index) =>
    qualified[index] ? `${names[index]} (${qualified[index]})` : names[index]!,
  );
  const labelCounts = new Map<string, number>();
  for (const label of labels) {
    labelCounts.set(label, (labelCounts.get(label) ?? 0) + 1);
  }
  return qualified.map((qualifier, index) => {
    if ((labelCounts.get(labels[index]!) ?? 0) <= 1) return qualifier;
    return qualifier ? `${qualifier} #${index + 1}` : `#${index + 1}`;
  });
}

export function ChannelActivity({
  channelId,
  owner,
  active,
}: {
  readonly channelId: string;
  readonly owner: string;
  readonly active: boolean;
}) {
  const feed = useChannelActivity(channelId, owner, active);
  return <ChannelActivityView feed={feed} />;
}

function activityHistoryBoundary(page: ActivityPage | undefined) {
  if (!page) return '';
  if (page.has_more) return 'Earlier activity is unavailable in this view.';

  const retention = `${page.retention_days} ${page.retention_days === 1 ? 'day' : 'days'}`;
  return page.items.length === 0
    ? `No events recorded in the last ${retention}.`
    : `End of available activity. Activity is retained for up to ${retention}.`;
}

export function ChannelActivityView({
  feed,
  recovery,
  inspectPartition,
}: {
  readonly feed: ChannelActivityFeed;
  readonly recovery?: ReactNode;
  readonly inspectPartition?: (consumer: string) => (() => void) | undefined;
}) {
  const { page, connection, retry } = feed;
  const shortIds = page ? resolveEventShortIds(page.items) : [];
  return (
    <div className="channel-activity">
      <div className="channel-activity__heading">
        <h3>Conversation activity</h3>
        <p>Recorded arrival, agent response and delivery status for the original event.</p>
      </div>
      <ActivityConnection connection={connection} retry={retry} refresh />
      {recovery}
      {!page ? (
        <p className="channel-activity__notice">
          Activity records haven’t loaded. No event or delivery status is confirmed by this view.
        </p>
      ) : null}
      <ol className="channel-activity__events">
        {page?.items.map((event, eventIndex) => {
          const shortId = shortIds[eventIndex] ?? shortActivityEventId(event.event_id);
          const eventTime =
            formatActivityTimestamp(event.received_at) ??
            formatActivityTimestamp(
              event.kind === 'event' ? event.source_occurred_at : event.occurred_at,
            );
          const consumerDisambiguators = resolveConsumerDisambiguators(event.consumers);
          const eventDetailsLabel = `Event details for event ${shortId}${eventTime ? `, ${eventTime}` : ''}`;
          return (
            <li key={event.event_id}>
              <Presence>
                <article className="channel-activity__event">
                  <header>
                    <div>
                      <p>
                        {activityActor(event)} · {event.source.platform ?? event.source.type}
                      </p>
                      <strong>
                        {activityLabel(event)} · {event.source.platform ?? event.source.type}
                      </strong>
                    </div>
                    <span className="channel-activity__badge">Activity recorded</span>
                  </header>
                  <QuotedContextSummary context={event.quoted_context} />
                  <div className="channel-activity__fact channel-activity__arrival">
                    <span
                      className="channel-activity__fact-icon channel-activity__fact-icon--confirmed"
                      aria-hidden="true"
                    >
                      <IconCheckOutline16 />
                    </span>
                    <div>
                      <strong>{event.source_refusal ? 'Refused at source' : 'Received'}</strong>
                      <p>
                        The original event is recorded ·{' '}
                        <ActivityTimestamp value={event.received_at} />
                      </p>
                    </div>
                  </div>
                  {event.source_refusal ? (
                    <p className="channel-activity__notice">
                      {event.source_refusal === 'attachment_unsupported'
                        ? 'This attachment could not be processed.'
                        : 'This message content could not be processed.'}
                    </p>
                  ) : event.consumers.length === 0 ? (
                    <p className="channel-activity__notice">
                      No Agent response or recipient delivery receipt is recorded.
                    </p>
                  ) : null}
                  {event.consumers.map((consumer, consumerIndex) => (
                    <ChannelReceiptFacts
                      key={consumer.consumer_id}
                      consumer={consumer}
                      eventId={shortId}
                      eventTime={eventTime}
                      consumerDisambiguator={consumerDisambiguators[consumerIndex]}
                      onInspectPartition={inspectPartition?.(consumer.consumer_id)}
                    />
                  ))}
                  <footer className="channel-activity__event-footer">
                    <p>
                      Original event · <code>{event.event_id}</code>
                    </p>
                    <details className="channel-activity__details">
                      <summary aria-label={eventDetailsLabel}>Event details</summary>
                      <dl>
                        <div>
                          <dt>
                            {event.kind === 'event' ? 'Source event time' : 'Recorded event time'}
                          </dt>
                          <dd>
                            <ActivityTimestamp
                              value={
                                event.kind === 'event'
                                  ? event.source_occurred_at
                                  : event.occurred_at
                              }
                            />
                          </dd>
                        </div>
                        <div>
                          <dt>Conversation</dt>
                          <dd>{event.conversation.id}</dd>
                        </div>
                      </dl>
                    </details>
                  </footer>
                </article>
              </Presence>
            </li>
          );
        })}
      </ol>
      <p className="channel-activity__notice">
        An agent’s reply isn’t proof the other side received it.
      </p>
      <p className="channel-activity__notice" role="status" aria-label="Activity history boundary">
        {activityHistoryBoundary(page)}
      </p>
      {page?.has_more ? (
        <p className="channel-field-hint">
          Showing {page.items.length} recent events (up to {page.limit}; retained for{' '}
          {page.retention_days} days).
        </p>
      ) : null}
    </div>
  );
}
