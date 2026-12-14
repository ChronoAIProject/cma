import { ApiError, RequestAborted, TransportError } from '@cma/client';

// A valid response for the same resource can predate the last accepted revision.
export class ReadRevisionBehind extends Error {
  constructor() {
    super('Sandbox lifecycle revision moved backwards.');
  }
}

export function classifyReadFailure(error: unknown) {
  if (
    error instanceof RequestAborted ||
    (error instanceof DOMException && error.name === 'AbortError')
  )
    return 'cancelled';
  if (error instanceof ApiError) return error.isRetryable ? 'temporary' : 'definitive';
  return error instanceof TransportError || error instanceof TypeError ? 'temporary' : 'definitive';
}
