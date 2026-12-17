import { rejectDuplicateJsonKeys } from './strictJson.js';
import { ProtocolError, ValidationError } from '../errors.js';

/** Default upper bound for one buffered response body. */
export const MAX_RESPONSE_BYTES = 8 * 1024 * 1024;

/** Bounded JSON decoding shared with non-problem browser authentication responses. */
export async function readJsonBody(
  response: Response,
  signal?: AbortSignal,
  allowEmpty = true,
  rejectDuplicateKeys = false,
): Promise<unknown> {
  const body = await readText(response, signal);
  if (allowEmpty && body.trim() === '') return null;
  if (
    !allowEmpty &&
    response.headers.get('content-type')?.split(';', 1)[0]?.trim().toLowerCase() !==
      'application/json'
  )
    throw new ProtocolError('operation expected a JSON response');
  try {
    const parsed: unknown = JSON.parse(body);
    if (rejectDuplicateKeys) rejectDuplicateJsonKeys(body);
    return parsed;
  } catch (cause) {
    throw new ProtocolError('response was not valid JSON', { cause });
  }
}

export async function readText(response: Response, signal?: AbortSignal): Promise<string> {
  const bytes = await readBytes(response, signal);
  try {
    return new TextDecoder('utf-8', { fatal: true }).decode(bytes);
  } catch (cause) {
    throw new ProtocolError('response body was not valid UTF-8', { cause });
  }
}

export async function readBytes(
  response: Response,
  signal?: AbortSignal,
  maxBytes = MAX_RESPONSE_BYTES,
): Promise<Uint8Array> {
  if (!Number.isSafeInteger(maxBytes) || maxBytes <= 0)
    throw new ValidationError('response byte limit must be a positive safe integer');
  const declared = contentLength(response);
  if (declared !== undefined && declared > maxBytes) {
    throw new ProtocolError(`response exceeds the ${String(maxBytes)}-byte boundary`);
  }
  if (response.body === null) {
    return new Uint8Array();
  }

  const reader = response.body.getReader();
  const chunks: Uint8Array[] = [];
  let size = 0;
  try {
    while (true) {
      const { done, value } = await readChunk(reader, signal);
      if (done) break;
      size += value.byteLength;
      if (size > maxBytes) {
        await reader.cancel();
        throw new ProtocolError(`response exceeds the ${String(maxBytes)}-byte boundary`);
      }
      chunks.push(value);
    }
  } finally {
    if (signal?.aborted === true) {
      await reader.cancel(signal.reason).catch(() => undefined);
    }
    reader.releaseLock();
  }

  const body = new Uint8Array(size);
  let offset = 0;
  for (const chunk of chunks) {
    body.set(chunk, offset);
    offset += chunk.byteLength;
  }
  return body;
}

async function readChunk(
  reader: ReadableStreamDefaultReader<Uint8Array>,
  signal: AbortSignal | undefined,
): Promise<ReadableStreamReadResult<Uint8Array>> {
  if (signal === undefined) {
    return reader.read();
  }
  if (signal.aborted) {
    throw abortError(signal);
  }
  return new Promise((resolve, reject) => {
    let settled = false;
    const finish = (complete: () => void) => {
      if (!settled) {
        settled = true;
        signal.removeEventListener('abort', onAbort);
        complete();
      }
    };
    const onAbort = () => finish(() => reject(abortError(signal)));
    signal.addEventListener('abort', onAbort, { once: true });
    reader.read().then(
      (result) => finish(() => resolve(result)),
      (cause: unknown) => finish(() => reject(cause)),
    );
  });
}

/** The caller's abort reason, or a standard AbortError when it supplied none. */
export function abortError(signal: AbortSignal): Error {
  return signal.reason instanceof Error
    ? signal.reason
    : new DOMException('the operation was aborted', 'AbortError');
}

function contentLength(response: Response): number | undefined {
  const raw = response.headers.get('content-length');
  if (raw === null) return undefined;
  const value = Number(raw);
  return Number.isSafeInteger(value) && value >= 0 ? value : undefined;
}
