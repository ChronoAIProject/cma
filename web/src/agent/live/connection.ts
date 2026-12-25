import type { V2AgentEventItem, V2CommandStatus } from '@cma/client';
import type { AgentDetail, AgentLiveEvent, WorkspaceDetail } from '../../api/types';
import type { ConversationState } from '../model';
import type { AgentV2Session } from '../transport/client';
import type { ChangeServer } from './changeDelivery';
import type { RecordPlace } from './earlierMessages';
import type { InterruptRequest, MessageRequest, QueueRow } from './input';
import type { InputServer, StatusServer } from './inputDelivery';

/** Where an Agent lives. It never moves, so an answer that names another place is refused. */
export interface Place {
  readonly workspaceId: string;
  readonly sandboxId: string;
}

export interface Details {
  readonly detail: AgentDetail;
  readonly workspace: WorkspaceDetail;
}

export type History = 'loading' | 'complete' | 'unavailable';

/** Applied at once to the conversation that is held at that moment, and to nothing else. */
export type Change = (current: ConversationState, history: History) => ConversationState;

export interface LoadRequest {
  readonly signal: AbortSignal;
  /** Workspace and Sandbox, if the check of access has named them. */
  readonly place?: Place;
  /**
   * Whether to forget what streams have brought. Such a load shows what is there before the
   * history is, and ends with `unavailable` if the history has a gap. Otherwise it completes what
   * is held, and ends complete or fails.
   */
  readonly anew: boolean;
  /** The first load of a visit. It uses what pointing at the link has just read. */
  readonly arriving?: boolean;
  /** The account was just checked. What was read right before may be shown. */
  readonly onChecked?: () => void;
}

export interface LoadedPart {
  readonly details: Details;
  readonly history: History;
  /** Absent while nothing of the conversation is there yet. */
  readonly change?: Change;
  /** Why the history has a gap, if a request was refused. */
  readonly failure?: unknown;
  /** The recorded events of the new protocol. They say what became of a Stop that this tab saved. */
  readonly items?: readonly V2AgentEventItem[];
}

export interface FollowRequest {
  readonly signal: AbortSignal;
  /** The stream starts at the position of this conversation. */
  readonly from: ConversationState;
  /** Stops at the present end instead of waiting for more. */
  readonly once?: boolean;
}

export type StreamFact =
  /** The server accepted the request. It has not sent anything yet and may close at once. */
  | { readonly type: 'accepted'; readonly change?: Change }
  | {
      readonly type: 'event';
      readonly change: Change;
      /** The Agent can take its first message, or its paused Sandbox is running again. */
      readonly about?: { readonly news: 'prepared' | 'resumed'; readonly at: string };
    };

/** What became of the actions that this tab has saved. Nothing here sends or repeats one. */
export interface Commands {
  /** Fails if the answer belongs to another command. */
  readonly status: (commandId: string, signal: AbortSignal) => Promise<V2CommandStatus>;
  /** Looks for the answer to the saved Stop that has none, and saves what it finds. */
  readonly findStop: (signal: AbortSignal) => Promise<void>;
}

/**
 * What waits for the Agent on the server, also from other tabs and other people. Both check the
 * account first. `leaves` is called right before the first request, which sees all up to then.
 */
export interface Queue {
  readonly list: (signal: AbortSignal, leaves?: () => void) => Promise<readonly QueueRow[]>;
  /**
   * The commands whose message needs a look by the owner. Nobody else may ask, and nobody else
   * does: this page opens only for an Agent that `useAgentAccess` calls `personalReady`.
   */
  readonly reviews: (signal: AbortSignal, leaves?: () => void) => Promise<readonly string[]>;
}

/**
 * One conversation on the server, in the protocol this tab has chosen. A call makes its requests
 * once. It never waits, repeats or shows anything, and what it reports belongs to the account
 * that was checked right before.
 */
export interface Connection {
  /** Reports each part as soon as it may be shown and ends with the last one. */
  readonly load: (request: LoadRequest, show: (part: LoadedPart) => void) => Promise<void>;
  /** For a conversation that is complete. Everything else that was prepared for it ends. */
  readonly readDetails: (place: Place, signal: AbortSignal) => Promise<Details>;
  /** The detail alone, for an Agent that is being prepared. */
  readonly readDetail: (signal: AbortSignal) => Promise<AgentDetail>;
  /** Whether the conversation has a position. Text that is shown early does not have one yet. */
  readonly canFollow: (conversation: ConversationState, history: History) => boolean;
  /** One stream. It ends when the server closes it and fails with the error otherwise. */
  readonly follow: (request: FollowRequest, report: (fact: StreamFact) => void) => Promise<void>;
  /**
   * Present if the answer to a message carries its events. The stream pauses while one is sent.
   * Takes the conversation at that moment and gives what reads the events of the answer.
   */
  readonly answer?: (
    from: ConversationState,
    report: (fact: StreamFact) => void,
  ) => (event: AgentLiveEvent) => void;
  /** Absent in the older protocol, whose stream says everything about an action. */
  readonly commands?: Commands;
  /** Absent in the older protocol, which has no list of what waits. */
  readonly queue?: Queue;
  /** For everything that is sent. This connection only reads. */
  readonly session?: AgentV2Session;
}

/** The events that come with the answer to a message, on their way into the conversation. */
export interface Answer {
  readonly read: (event: AgentLiveEvent) => void;
  /** Aborted as soon as nothing is read any more. The stream brings what is left. */
  readonly signal: AbortSignal;
  readonly end: () => void;
}

/** The conversation that is open, for a protocol whose answer to a message carries its events. */
export interface OpenConversation {
  /** Pauses the stream until the answer ends. Absent if the stream brings everything. */
  readonly answer: () => Answer | undefined;
  /** Aborted when the page of the conversation is closed. */
  readonly signal: AbortSignal;
}

/** The requests about the messages of this tab, in the protocol that it has chosen. */
export interface MessageRequests extends Required<Pick<InputServer, 'find' | 'submit'>> {
  /** The rest is absent in the older protocol. */
  readonly questions?: Pick<StatusServer, 'check' | 'status'>;
  readonly change?: ChangeServer['change'];
  /** What a message has to ask for now to stop this response. */
  readonly interruption?: (
    target: Pick<InterruptRequest, 'responseId' | 'turn'>,
  ) => Promise<MessageRequest>;
}

/** What sending needs from the check that opened the conversation. */
export interface CheckedAccount {
  readonly user: string;
  /** Asks the server who is signed in, before every request that sends. Fails for another one. */
  readonly check: (signal?: AbortSignal) => Promise<void>;
  /** Looks only at this tab, and fails once it belongs to another account. */
  readonly requireCurrent: () => void;
  /** Where this tab saves the messages of this Agent. */
  readonly record: Pick<RecordPlace, 'storage' | 'key' | 'epoch'>;
  readonly messages: (conversation: OpenConversation) => MessageRequests;
}

export interface Connected {
  readonly connection: Connection;
  /** Absent for a page that keeps no records, such as one without a sign-in. */
  readonly account?: CheckedAccount;
}
