/** When an owner may send its next request, on the clock of the store that holds it. */
interface RetryDeadline {
  readonly retryAt: number;
  /** Consecutive failures so far, for callers that back off further each time. */
  readonly failures?: number;
}

interface OwnerDeadlines<Deadline> {
  readonly entries: Map<string, Deadline>;
  overflow?: Deadline;
}

function later<Deadline extends RetryDeadline>(current: Deadline | undefined, next: Deadline) {
  if (!current) return next;
  const deadline = current.retryAt >= next.retryAt ? current : next;
  return { ...deadline, failures: Math.max(current.failures ?? 0, next.failures ?? 0) };
}

/**
 * In-memory "do not request before" times for an owner object and a key. They hold
 * timing only, never a response, and are collected together with their owner.
 */
export function createRetryDeadlines<Deadline extends RetryDeadline = RetryDeadline>({
  now = () => Date.now(),
  limit = Infinity,
}: { readonly now?: () => number; readonly limit?: number } = {}) {
  const owners = new WeakMap<object, OwnerDeadlines<Deadline>>();
  return {
    /** The key's own deadline. It stays readable after it passes, until the next refusal. */
    get: (owner: object, key: string) => owners.get(owner)?.entries.get(key),

    /** The deadline shared by keys that arrived when the owner's store was full. */
    overflow: (owner: object) => owners.get(owner)?.overflow,

    /** Record a refusal. The later deadline wins, and the failure count never drops. */
    extend(owner: object, key: string, next: Deadline): Deadline {
      let deadlines = owners.get(owner);
      if (!deadlines) {
        deadlines = { entries: new Map() };
        owners.set(owner, deadlines);
      }
      const { entries } = deadlines;
      const time = now();
      for (const [other, { retryAt }] of entries) if (retryAt <= time) entries.delete(other);
      if (entries.has(key) || entries.size < limit) {
        const deadline = later(entries.get(key), next);
        entries.set(key, deadline);
        return deadline;
      }
      // Evicting a live deadline would let its key skip the server's pacing.
      const { overflow } = deadlines;
      deadlines.overflow = later(overflow && overflow.retryAt > time ? overflow : undefined, next);
      return deadlines.overflow;
    },

    /** Forget the deadline a caller observed, unless a newer refusal has replaced it. */
    clear(owner: object, key: string, observed: Deadline | undefined) {
      const entries = owners.get(owner)?.entries;
      if (observed && entries?.get(key) === observed) entries.delete(key);
    },

    reset(owner: object) {
      owners.delete(owner);
    },
  };
}
