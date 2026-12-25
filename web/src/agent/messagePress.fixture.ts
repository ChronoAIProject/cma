import { expect } from 'vitest';

/** What the page gets with the text of a press: whether the box still has it, and what empties it. */
export const aPress: unknown = expect.objectContaining({
  current: expect.any(Function),
  saved: expect.any(Function),
});
