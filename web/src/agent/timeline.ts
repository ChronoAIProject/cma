import { screenOperation } from './screenOperations';
import type {
  ApprovalRequest,
  ConversationMessage,
  PlanSnapshot,
  ReasoningBlock,
  RecoveryNotice,
  ToolCall,
} from './model';
import { toolOutcome } from './toolStatus';

export type Entry =
  | { kind: 'message'; item: ConversationMessage }
  | { kind: 'tool'; item: ToolCall }
  | { kind: 'command'; item: ToolCall }
  | { kind: 'reasoning'; item: ReasoningBlock }
  | { kind: 'approval'; item: ApprovalRequest }
  | { kind: 'plan'; item: PlanSnapshot }
  | { kind: 'recovery'; item: RecoveryNotice };

/** Two or more tool calls with nothing else recorded between them. */
export interface ToolGroup {
  readonly kind: 'tools';
  /** Keyed by its first call, which stays first while later calls join. */
  readonly id: string;
  readonly items: readonly ToolCall[];
  /** A recorded failure remains in the collapsed summary. */
  readonly failed: boolean;
}

/** A message of this tab that the conversation does not show yet. */
export interface SentMessage {
  readonly id: string;
  readonly text: string;
  readonly status: string;
  readonly sending: boolean;
  /** The server has it. */
  readonly commandId?: string;
}
export type SentEntry = { kind: 'sent'; item: SentMessage; runId: string };
export type TimelineEntry = Entry | SentEntry;
export type TimelineItem = TimelineEntry | ToolGroup;

/**
 * Fold each run of consecutive tool entries into one group. A lone call stays a
 * row of its own, because a disclosure around one row only adds a click.
 */
export function groupToolCalls(entries: readonly TimelineEntry[]): TimelineItem[] {
  const items: TimelineItem[] = [];
  let run: ToolCall[] = [];
  const flush = () => {
    const [first] = run;
    if (first === undefined) return;
    if (run.length === 1) items.push({ kind: 'tool', item: first });
    else
      items.push({
        kind: 'tools',
        id: `tools:${first.id}`,
        items: run,
        // Failure is a recorded status, so the active turn does not change it.
        failed: run.some((tool) => toolOutcome(tool, undefined) === 'failed'),
      });
    run = [];
  };
  for (const entry of entries) {
    if (entry.kind === 'tool') {
      if (
        run.length > 0 &&
        (run[0]!.runId !== entry.item.runId ||
          Boolean(screenOperation(run[0]!)) !== Boolean(screenOperation(entry.item)))
      )
        flush();
      run.push(entry.item);
      continue;
    }
    flush();
    items.push(entry);
  }
  flush();
  return items;
}
