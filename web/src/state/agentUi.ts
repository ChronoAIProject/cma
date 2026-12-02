import { useState } from 'react';

function headerStorageKey(viewerId: string | undefined): string {
  return viewerId === undefined ? 'cma:agent-header:pinned' : `cma:agent-header:${viewerId}:pinned`;
}

/** Whether this viewer pinned the Agent header open. Unreadable storage means not pinned. */
export function storedHeaderPin(viewerId: string | undefined): boolean {
  try {
    return localStorage.getItem(headerStorageKey(viewerId)) === 'true';
  } catch {
    // Blocked or unavailable storage: the header starts collapsed, as for a new viewer.
    return false;
  }
}

/**
 * The Agent header's pin, remembered per viewer in this browser — §13.
 *
 * A failed write still pins the header for this view; it only means the
 * choice will not be there on the next visit, which is the same as storage
 * not existing at all.
 */
export function useHeaderPin(viewerId: string | undefined): [boolean, (pinned: boolean) => void] {
  const [pinned, setPinned] = useState(() => storedHeaderPin(viewerId));
  const change = (next: boolean) => {
    setPinned(next);
    try {
      if (next) localStorage.setItem(headerStorageKey(viewerId), 'true');
      else localStorage.removeItem(headerStorageKey(viewerId));
    } catch {
      // The pin applies to this view only; see above.
    }
  };
  return [pinned, change];
}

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

  constructor(private readonly owner?: string) {
    if (owner === undefined) return;
    try {
      const stored = JSON.parse(sessionStorage.getItem(storageKey) ?? 'null') as {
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
    if (this.storageFailed) return;
    try {
      sessionStorage.setItem(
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
