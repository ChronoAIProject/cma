/**
 * Numbers for sequences that a test repeats from their `seed` (mulberry32). Neighbouring seeds have
 * nothing in common. Only whole 32-bit steps keep every digit: a generator that multiplies ordinary
 * numbers loses some, and soon all its sequences run in one small circle.
 */
export function random(seed: number) {
  let state = seed;
  /** A whole number from 0 up to, but without, `count`. */
  return (count: number) => {
    state = (state + 0x6d2b79f5) | 0;
    let mixed = Math.imul(state ^ (state >>> 15), state | 1);
    mixed ^= mixed + Math.imul(mixed ^ (mixed >>> 7), mixed | 61);
    return Math.floor((((mixed ^ (mixed >>> 14)) >>> 0) / 2 ** 32) * count);
  };
}
