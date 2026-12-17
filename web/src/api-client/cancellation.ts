/** Cancels API requests that share a caller-owned lifetime. */
export function createRequestCancellation(): AbortController {
  return new AbortController();
}
