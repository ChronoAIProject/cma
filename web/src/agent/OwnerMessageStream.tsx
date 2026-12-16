import { useContext, type ComponentProps } from 'react';
import type { CmaWebClient } from '../api/client';
import { resourceScopeId } from '../data/sourceIdentity';
import { MessageStream } from './MessageStream';
import { conversationMedia } from './mediaSources';
import { AccessConversation } from './AgentAccessRequests';

interface OwnerMessageStreamProps extends Omit<
  ComponentProps<typeof MessageStream>,
  'retainedOutput' | 'deliverables' | 'media'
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
  const access = useContext(AccessConversation);
  return (
    <MessageStream
      {...stream}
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
      {access?.controls}
      {children}
    </MessageStream>
  );
}
