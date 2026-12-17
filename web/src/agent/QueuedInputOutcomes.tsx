import { useState } from 'react';
import { AsyncStatus } from '../ui/AsyncStatus';
import { Button } from '../ui/Button';
import { IconCloseOutline16 } from '../ui/icons';
import { UserMessage } from './UserMessage';
import { presentUserMessage } from './attachments';
import { queuedOutcomeText, type QueuedInputOutcome } from './transport/queuedCommandOutcomes';
import './QueuedInputOutcomes.css';
import { ExpiredMessageActions } from './ExpiredMessageActions';

export function QueuedInputOutcomes({
  items,
  onRefresh,
  error,
  onRestore,
  restoreDisabled,
}: {
  readonly error?: string;
  readonly items: readonly QueuedInputOutcome[];
  readonly onRefresh: () => void;
  readonly onRestore?: (text: string) => void;
  readonly restoreDisabled?: boolean;
}) {
  const [dismissed, setDismissed] = useState<ReadonlySet<string>>(new Set());
  const shown = items.flatMap((item) => {
    if (item.kind === 'failed' && dismissed.has(item.commandId)) return [];
    const message = queuedOutcomeText[item.kind];
    return message === undefined ? [] : [{ ...item, message }];
  });
  return (
    <>
      {shown.length ? (
        <section className="queued-input-outcomes" aria-label="Message status">
          <OutcomeList
            items={shown}
            onDismiss={(id) => setDismissed((previous) => new Set(previous).add(id))}
            onRestore={onRestore}
            restoreDisabled={restoreDisabled}
          />
          {shown.some((item) => !item.terminal) ? (
            <Button variant="outline" size="sm" onClick={onRefresh}>
              Refresh status
            </Button>
          ) : null}
        </section>
      ) : null}
      {error ? (
        <p className="queued-messages__error">
          <AsyncStatus as="span" kind="refresh" message={error} />{' '}
          <Button size="sm" onClick={onRefresh}>
            Refresh queue
          </Button>
        </p>
      ) : null}
    </>
  );
}

function OutcomeList({
  items,
  onDismiss,
  onRestore,
  restoreDisabled,
}: {
  readonly items: readonly (QueuedInputOutcome & { readonly message: string })[];
  readonly onDismiss: (id: string) => void;
  readonly onRestore?: (text: string) => void;
  readonly restoreDisabled?: boolean;
}) {
  return (
    <ol className="queued-input-outcomes__list">
      {items.map((item) => (
        <li key={item.commandId}>
          <article aria-label={item.input ? 'You' : 'Previously submitted message'}>
            {item.input ? (
              <UserMessage message={presentUserMessage(item.input)} />
            ) : item.kind !== 'failed' ? (
              <p>Previously submitted message</p>
            ) : null}
            <AsyncStatus
              className="queued-input-outcomes__status"
              kind="refresh"
              message={item.message}
            />
            {item.kind === 'failed' && item.terminal ? (
              <Button
                size="sm"
                icon={<IconCloseOutline16 />}
                aria-label="Dismiss message notice"
                title="Dismiss message notice"
                onClick={() => onDismiss(item.commandId)}
              />
            ) : null}
            {(item.kind === 'expired' || item.kind === 'unsent') && item.terminal ? (
              <ExpiredMessageActions
                input={item.input}
                onRestore={onRestore}
                disabled={restoreDisabled}
              />
            ) : null}
          </article>
        </li>
      ))}
    </ol>
  );
}
