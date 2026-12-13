import { AsyncStatus } from '../ui/AsyncStatus';
import { Button } from '../ui/Button';
import { UserMessage } from './UserMessage';
import { presentUserMessage } from './attachments';
import { queuedOutcomeText, type QueuedInputOutcome } from './transport/queuedCommandOutcomes';
import './QueuedInputOutcomes.css';
import styles from './QueuedInputOutcomes.module.css';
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
  const shown = items.flatMap((item) => {
    const message = queuedOutcomeText[item.kind];
    return message === undefined ? [] : [{ ...item, message }];
  });
  const only = shown.length === 1 ? shown[0] : undefined;
  if (only?.kind === 'failed' && only.terminal && !only.input && !error)
    return (
      <section aria-label="Message status" className={styles.failure}>
        <article aria-label="Previously submitted message">
          <AsyncStatus
            as="span"
            kind="refresh"
            message="Message failed. Check the chat before retrying."
          />
        </article>
      </section>
    );
  return (
    <>
      {shown.length ? (
        <section className="queued-input-outcomes" aria-label="Message status">
          <OutcomeList items={shown} onRestore={onRestore} restoreDisabled={restoreDisabled} />
          {shown.some((item) => !item.terminal) ? (
            <Button size="sm" onClick={onRefresh}>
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
  onRestore,
  restoreDisabled,
}: {
  readonly items: readonly (QueuedInputOutcome & { readonly message: string })[];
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
            ) : (
              <p>Previously submitted message</p>
            )}
            <AsyncStatus
              className="queued-input-outcomes__status"
              kind="refresh"
              message={item.message}
            />
            {item.kind === 'expired' && item.terminal ? (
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
