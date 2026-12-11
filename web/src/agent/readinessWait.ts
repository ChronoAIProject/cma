/** Bounded readiness fallback; event hints never authorize an action themselves. */
export class ReadinessWake {
  private readonly listeners = new Set<() => void>();
  hint() {
    for (const listener of this.listeners) listener();
  }
  subscribe(listener: () => void) {
    this.listeners.add(listener);
    return () => this.listeners.delete(listener);
  }
}

export function readinessDelay(attempt: number, base = 1000) {
  return Math.min(base * 2 ** Math.min(attempt, 3), 5000) * (0.9 + Math.random() * 0.2);
}
