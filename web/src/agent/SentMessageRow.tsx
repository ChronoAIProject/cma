import { AsyncStatus } from '../ui/AsyncStatus';
import { presentUserMessage } from './attachments';
import { MessageFooter } from './MessageFooter';
import type { SentMessage } from './timeline';
import { UserMessage } from './UserMessage';

export function SentMessageRow({
  message: { id, text, status },
  author,
}: {
  readonly message: SentMessage;
  readonly author: string;
}) {
  const message = presentUserMessage(text);
  return (
    <article className="message message--user" aria-label={author} data-message-key={`local:${id}`}>
      <div className="message__body">
        <UserMessage message={message} />
        <AsyncStatus as="span" className="message__delivery" kind="refresh" message={status} />
        <MessageFooter
          id={id}
          userMessage
          canVote={false}
          content={message.copyText}
          committed={false}
        />
      </div>
    </article>
  );
}
