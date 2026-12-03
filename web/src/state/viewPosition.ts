import { tabRecoveryGeneration, tabStorage } from './persisted';
interface ReadingAnchor {
  readonly key: string;
  readonly offset: number;
}

interface ScrollPosition {
  top: number;
  pinned: boolean;
  anchor?: ReadingAnchor;
}

export interface AgentViewPosition extends ScrollPosition {
  readonly persist?: () => void;
}

const storageKey = 'cma:agent-reading-positions';
const maxPositions = 6;
const blank = (): AgentViewPosition => ({ top: 0, pinned: true });

function isPosition(value: unknown): value is ScrollPosition {
  if (typeof value !== 'object' || value === null) return false;
  const { pinned, top, anchor } = value as Partial<ScrollPosition>;
  return (
    typeof pinned === 'boolean' &&
    typeof top === 'number' &&
    Number.isFinite(top) &&
    top >= 0 &&
    (anchor === undefined ||
      (typeof anchor === 'object' &&
        anchor !== null &&
        typeof anchor.key === 'string' &&
        /^message:event:[1-9]\d*$/.test(anchor.key) &&
        Number.isFinite(anchor.offset)))
  );
}

/** One account's bounded reading positions, scoped to the current browser tab. */
export class AgentViewPositions {
  private readonly values = new Map<string, AgentViewPosition>();
  private storageFailed = false;
  private readonly generation = tabRecoveryGeneration();

  constructor(private readonly owner?: string) {
    if (owner === undefined) return;
    try {
      const stored = JSON.parse(tabStorage().getItem(storageKey) ?? 'null') as {
        owner?: unknown;
        positions?: unknown;
      } | null;
      if (stored?.owner !== owner || !Array.isArray(stored.positions)) return;
      for (const entry of stored.positions.slice(-maxPositions)) {
        if (!Array.isArray(entry) || typeof entry[0] !== 'string' || !isPosition(entry[1]))
          continue;
        const [id, { top, pinned, anchor }] = entry as [string, ScrollPosition];
        this.values.set(id, { top, pinned, anchor, persist: () => this.persist() });
      }
    } catch (error: unknown) {
      console.debug('[agent.scroll] Could not restore tab reading positions.', {
        reason: error instanceof Error ? error.name : 'unknown',
      });
    }
  }

  forAgent(id: string | undefined): AgentViewPosition | undefined {
    if (id === undefined) return undefined;
    const value =
      this.values.get(id) ??
      (this.owner === undefined ? blank() : { ...blank(), persist: () => this.persist() });
    this.values.delete(id);
    this.values.set(id, value);
    if (this.values.size > maxPositions) this.values.delete(this.values.keys().next().value!);
    return value;
  }

  private persist() {
    if (this.storageFailed || this.generation !== tabRecoveryGeneration()) return;
    try {
      tabStorage().setItem(
        storageKey,
        JSON.stringify({ owner: this.owner, positions: [...this.values] }),
      );
    } catch (error: unknown) {
      this.storageFailed = true;
      console.debug('[agent.scroll] Could not save tab reading positions.', {
        reason: error instanceof Error ? error.name : 'unknown',
      });
    }
  }
}
