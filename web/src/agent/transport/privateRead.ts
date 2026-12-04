export async function readWithIdentity<T>(
  authorize: (signal: AbortSignal) => Promise<void>,
  read: (signal: AbortSignal) => Promise<T>,
  signal: AbortSignal,
): Promise<T> {
  signal.throwIfAborted();
  const group = new AbortController();
  const attempt = AbortSignal.any([signal, group.signal]);
  try {
    const [, result] = await Promise.all([
      Promise.resolve().then(() => authorize(attempt)),
      Promise.resolve().then(() => read(attempt)),
    ]);
    attempt.throwIfAborted();
    return result;
  } finally {
    group.abort();
  }
}
