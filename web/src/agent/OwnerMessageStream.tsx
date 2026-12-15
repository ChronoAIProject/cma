import type { ComponentProps } from 'react';
import type { CmaWebClient } from '../api/client';
import { MessageStream } from './MessageStream';
import { conversationMedia } from './mediaSources';
import { AgentAccessRequests } from './AgentAccessRequests';
import type { ConversationMessage } from './model';

interface OwnerMessageStreamProps extends Omit<
  ComponentProps<typeof MessageStream>,
  'retainedOutput' | 'deliverables' | 'media' | 'afterMessage'
> {
  readonly client?: CmaWebClient;
  readonly agentId: string;
  readonly viewerId?: string;
  readonly authorized: boolean;
  readonly accessRequests?: Omit<
    ComponentProps<typeof AgentAccessRequests>,
    'agentId' | 'owner' | 'render'
  >;
}

/** Keep owner conversation reads scoped to the currently authorized Agent. */
export function OwnerMessageStream({
  client,
  agentId,
  viewerId,
  authorized,
  accessRequests,
  children,
  ...stream
}: OwnerMessageStreamProps) {
  const draw = (props: Pick<ComponentProps<typeof MessageStream>, 'afterMessage' | 'children'>) => (
    <MessageStream
      {...stream}
      {...props}
      retainedOutput={client && viewerId && authorized ? { client, agentId, viewerId } : undefined}
      deliverables={
        client?.deliverables && viewerId && authorized
          ? { agentId, viewerId, client: client.deliverables }
          : undefined
      }
      media={conversationMedia(
        agentId,
        client?.files,
        authorized && !stream.retained,
        stream.conversation.runtimeMetadata?.workingDirectory,
      )}
    />
  );
  if (!accessRequests) return draw({ children });
  return (
    <AgentAccessRequests
      key={agentId}
      agentId={agentId}
      owner={viewerId}
      {...accessRequests}
      render={({ controls, outcome }) => {
        const sequence = outcome?.sequence;
        const anchor =
          sequence === undefined
            ? undefined
            : lastAssistantAtOrBefore(stream.conversation.messages, sequence);
        return draw({
          afterMessage: anchor && outcome ? { id: anchor.id, content: outcome.content } : undefined,
          children: (
            <>
              {anchor ? null : outcome?.content}
              {controls}
              {children}
            </>
          ),
        });
      }}
    />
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
