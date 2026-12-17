import type { FirstMessageState } from '../api/types';
import type { ConversationState } from './model';

export function firstTaskNeedsExactOutcome(first: FirstMessageState | undefined) {
  return (
    first?.purpose === 'task' &&
    (first.state === 'recovery_required' || first.state === 'dispatch_fenced')
  );
}

export function firstTaskTerminalObserved(
  first: FirstMessageState,
  outcomes: ConversationState['turnOutcomes'],
) {
  if (firstTaskNeedsExactOutcome(first))
    return first.turnSequence !== undefined && outcomes?.[first.turnSequence] !== undefined;
  const queuedTurn = first.state === 'queued' ? first.turnSequence : undefined;
  return Object.entries(outcomes ?? {}).some(([id, outcome]) => {
    const turn = Number(id);
    if (!Number.isSafeInteger(turn) || turn <= 0) return false;
    return (
      queuedTurn === undefined ||
      turn > queuedTurn ||
      (turn === queuedTurn && outcome === 'completed')
    );
  });
}

export interface RecordedFirstTaskEvidence {
  readonly incarnation: string;
  readonly first: FirstMessageState;
}

export function matchesFirstTask(
  evidence: RecordedFirstTaskEvidence | undefined,
  first: FirstMessageState | undefined,
) {
  return (
    evidence !== undefined &&
    first !== undefined &&
    evidence.first.queuedAt === first.queuedAt &&
    evidence.first.state === first.state &&
    evidence.first.turnSequence === first.turnSequence
  );
}
