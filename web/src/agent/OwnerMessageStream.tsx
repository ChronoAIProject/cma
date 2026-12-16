import { useContext, type ComponentProps } from 'react';
import type { CmaWebClient } from '../api/client';
import { resourceScopeId } from '../data/sourceIdentity';
import { MessageStream } from './MessageStream';
import { conversationMedia } from './mediaSources';
import { AccessConversation } from './AgentAccessRequests';
import type { ConversationMessage } from './model';

interface OwnerMessageStreamProps extends Omit<
  ComponentProps<typeof MessageStream>,
  'retainedOutput' | 'deliverables' | 'media' | 'afterMessage'
> {
  readonly client?: CmaWebClient;
  readonly agentId: string;
  readonly viewerId?: string;
  readonly authorized: boolean;
  readonly recheckingDeliveries?: boolean;
  readonly deliveryOwnerMismatch?: boolean;
}

/** Keep owner conversation reads scoped to the currently authorized Agent. */
export function OwnerMessageStream({
  client,
  agentId,
  viewerId,
  authorized,
  recheckingDeliveries = false,
  deliveryOwnerMismatch = false,
  children,
  ...stream
}: OwnerMessageStreamProps) {
  const deliveryClient = client?.deliverables;
  const sourceId = resourceScopeId(deliveryClient);
  const { controls, outcome } = useContext(AccessConversation) ?? {};
  const anchor =
    outcome?.sequence === undefined
      ? undefined
      : lastAssistantAtOrBefore(stream.conversation.messages, outcome.sequence);
  return (
    <MessageStream
      {...stream}
      afterMessage={anchor && outcome ? { id: anchor.id, content: outcome.content } : undefined}
      retainedOutput={client && viewerId && authorized ? { client, agentId, viewerId } : undefined}
      deliverables={
        !deliveryOwnerMismatch && deliveryClient && viewerId
          ? authorized
            ? { agentId, viewerId, client: deliveryClient }
            : recheckingDeliveries && !stream.retained && sourceId !== null
              ? { kind: 'rechecking', agentId, viewerId, sourceId }
              : undefined
          : undefined
      }
      media={conversationMedia(
        agentId,
        client?.files,
        authorized && !stream.retained,
        stream.conversation.runtimeMetadata?.workingDirectory,
      )}
    >
      {anchor ? null : outcome?.content}
      {controls}
      {children}
    </MessageStream>
  );
}

function lastAssistantAtOrBefore(messages: readonly ConversationMessage[], sequence: number) {
  let anchor: ConversationMessage | undefined;
  let latest = 0;
  for (const message of messages) {
    const at = message.sequence;
    if (
      message.role === 'assistant' &&
      !message.liveOnly &&
      at !== undefined &&
      at > latest &&
      at <= sequence
    ) {
      latest = at;
      anchor = message;
    }
  }
  return anchor;
}
