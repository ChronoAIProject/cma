import { AsyncStatus } from '../ui/AsyncStatus';
import { presentUserMessage } from './attachments';
import { MessageFooter } from './MessageFooter';
import type { OptimisticMessage } from './optimisticMessages';
import { UserMessage } from './UserMessage';

export function OptimisticMessageRow({
  message,
  author,
}: {
  readonly message: OptimisticMessage;
  readonly author: string;
}) {
  const presentation = presentUserMessage(message.content);
  return (
    <article
      className={`message message--user${message.queued ? ' message--queued' : ''}`}
      aria-label={author}
      data-message-key={`local:${message.id}`}
    >
      <div className="message__body">
        <UserMessage message={presentation} />
        <AsyncStatus
          as="span"
          className="message__delivery"
          kind="refresh"
          message={
            message.state === 'sending'
              ? 'Sending…'
              : message.state === 'accepted'
                ? message.queued
                  ? 'Queued'
                  : 'Sent'
                : message.state === 'unconfirmed'
                  ? 'Awaiting confirmation'
                  : 'Not sent'
          }
        />
        <MessageFooter
          id={message.id}
          userMessage
          canVote={false}
          at={message.at}
          content={presentation.copyText}
          committed={false}
        />
      </div>
    </article>
  );
}
