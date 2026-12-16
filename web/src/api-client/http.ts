import {
  headersFor,
  observeResponse,
  resolveRequestId,
  responseRequestId,
  urlOf,
  type ResolvedConfig,
  type ResponseMetadata,
} from './config.js';
import {
  ApiError,
  CmaError,
  ProtocolError,
  RequestAborted,
  TimeoutError,
  TransportError,
  ValidationError,
} from './errors.js';
import { retryAfterMilliseconds } from './retryAfter.js';
import { MAX_RESPONSE_BYTES, abortError, readBytes, readJsonBody, readText } from './http/body.js';
import { errorFromBody } from './http-problem.js';
import { rejectDuplicateJsonKeys } from './http/strictJson.js';
import { SandboxFundingError } from './sandbox-funding.js';

export { errorFromBody } from './http-problem.js';
export { retryAfterMilliseconds } from './retryAfter.js';
export { readBytes, readJsonBody, readText } from './http/body.js';

/** Deadline and cancellation controls shared by every operation. */
export interface OperationOptions {
  readonly signal?: AbortSignal;
  readonly timeoutMs?: number;
  /** Correlation id for the complete caller-visible operation. */
  readonly requestId?: string;
}

/** Options for one HTTP request. */
export interface RequestOptions extends OperationOptions {
  readonly beforeDispatch?: () => void;
  readonly cache?: RequestCache;
  readonly redirect?: RequestRedirect;
  readonly referrerPolicy?: ReferrerPolicy;
  readonly credentials?: 'same-origin';
  readonly method?: string;
  readonly body?: unknown;
  /** Binary body for upload endpoints; mutually exclusive with JSON body. */
  readonly rawBody?: Blob;
  readonly headers?: HeadersInit;
  readonly requireJson?: boolean;
  readonly rejectDuplicateKeys?: boolean;
  readonly expectedStatus?: number | readonly number[];
  readonly decodeFailure?: (response: Response, signal: AbortSignal) => Promise<ApiError>;
}

interface CompletedResponse {
  readonly response: Response;
  readonly metadata: ResponseMetadata;
}

/** Open and validate an HTTP response without consuming its successful body. */
export async function requestResponse(
  config: ResolvedConfig,
  path: string,
  options: RequestOptions = {},
): Promise<Response> {
  return withDeadline(config, options, async (signal, requestId) => {
    const { response, metadata } = await send(config, path, options, signal, requestId);
    await requireSuccess(response, options.expectedStatus, signal, metadata.requestId);
    return response;
  });
}

/** Make one request whose successful body is JSON. */
export async function request(
  config: ResolvedConfig,
  path: string,
  options: RequestOptions = {},
): Promise<unknown> {
  return requestDecoded(config, path, options, async (response, signal) => {
    if (response.status === 204) {
      return null;
    }
    return readJsonBody(response, signal, !options.requireJson, options.rejectDuplicateKeys);
  });
}

/** Decode response bodies within the request deadline, including optional failure receipts. */
export function requestDecoded<T>(
  config: ResolvedConfig,
  path: string,
  options: RequestOptions,
  decode: (response: Response, signal: AbortSignal) => Promise<T>,
  decodeReceipt?: (status: number, body: unknown) => T | undefined,
): Promise<T> {
  return withDeadline(config, options, async (signal, requestId) => {
    const { response, metadata } = await send(config, path, options, signal, requestId);
    if (!response.ok && options.decodeFailure) throw await options.decodeFailure(response, signal);
    if (!response.ok && decodeReceipt) {
      const outcome = await errorFromResponse(response, signal, metadata.requestId, decodeReceipt);
      if (outcome instanceof Error) throw outcome;
      return outcome;
    }
    await requireSuccess(response, options.expectedStatus, signal, metadata.requestId);
    return decode(response, signal);
  });
}

/** Make one request whose successful response must not carry a body. */
export async function requestVoid(
  config: ResolvedConfig,
  path: string,
  options: RequestOptions = {},
): Promise<void> {
  await withDeadline(config, options, async (signal, requestId) => {
    const { response, metadata } = await send(config, path, options, signal, requestId);
    await requireSuccess(response, options.expectedStatus, signal, metadata.requestId);
    const body = await readText(response, signal);
    if (body.trim() !== '') {
      throw new ProtocolError(`HTTP ${String(response.status)} unexpectedly carried a body`);
    }
  });
}

/** Make one request whose successful body is opaque bytes. */
export async function requestBytes(
  config: ResolvedConfig,
  path: string,
  options: RequestOptions = {},
  maxBytes = MAX_RESPONSE_BYTES,
): Promise<Uint8Array> {
  return requestDecoded(config, path, options, (response, signal) =>
    readBytes(response, signal, maxBytes),
  );
}

/** Execute a request under one caller-visible deadline and correlation id. */
export async function withDeadline<T>(
  config: ResolvedConfig,
  options: OperationOptions,
  operation: (signal: AbortSignal, requestId: string) => Promise<T>,
): Promise<T> {
  return withOperationDeadline(config, options, async (signal) => {
    const requestId = await resolveRequestId(config, options.requestId);
    throwIfSignalAborted(signal);
    return operation(signal, requestId);
  });
}

/** Execute work under a deadline that the operation may renew after progress. */
export async function withOperationDeadline<T>(
  config: ResolvedConfig,
  options: OperationOptions,
  operation: (signal: AbortSignal, renewDeadline: () => void) => Promise<T>,
): Promise<T> {
  const timeoutMs = options.timeoutMs ?? config.requestTimeoutMs;
  if (!Number.isSafeInteger(timeoutMs) || timeoutMs <= 0) {
    throw new ValidationError('timeoutMs must be a positive safe integer');
  }
  if (options.signal?.aborted === true) {
    throw new RequestAborted(undefined, { cause: options.signal.reason });
  }

  const controller = new AbortController();
  let timedOut = false;
  const onAbort = () => controller.abort(options.signal?.reason);
  options.signal?.addEventListener('abort', onAbort, { once: true });
  const expire = () => {
    timedOut = true;
    controller.abort();
  };
  let timer = setTimeout(expire, timeoutMs);
  const renewDeadline = () => {
    clearTimeout(timer);
    timer = setTimeout(expire, timeoutMs);
  };

  try {
    const value = await raceWithAbortSignal(controller.signal, () =>
      operation(controller.signal, renewDeadline),
    );
    throwIfSignalAborted(controller.signal);
    return value;
  } catch (cause) {
    if (isAborted(options.signal)) {
      throw new RequestAborted(undefined, { cause });
    }
    if (timedOut) {
      throw new TimeoutError(timeoutMs, { cause });
    }
    if (cause instanceof CmaError) {
      throw cause;
    }
    throw new TransportError(`cannot reach the control plane: ${messageOf(cause)}`, { cause });
  } finally {
    clearTimeout(timer);
    options.signal?.removeEventListener('abort', onAbort);
  }
}

function isAborted(signal: AbortSignal | undefined): boolean {
  return signal?.aborted === true;
}

/** Race one asynchronous boundary against an abort signal. */
export async function raceWithAbortSignal<T>(
  signal: AbortSignal,
  operation: () => Promise<T>,
): Promise<T> {
  throwIfSignalAborted(signal);
  let onAbort: (() => void) | undefined;
  const aborted = new Promise<never>((_resolve, reject) => {
    onAbort = () => reject(abortError(signal));
    signal.addEventListener('abort', onAbort, { once: true });
  });
  try {
    return await Promise.race([
      Promise.resolve().then(() => {
        throwIfSignalAborted(signal);
        return operation();
      }),
      aborted,
    ]);
  } finally {
    if (onAbort !== undefined) {
      signal.removeEventListener('abort', onAbort);
    }
  }
}

/** Stop work before it can cross another boundary after cancellation. */
export function throwIfSignalAborted(signal: AbortSignal): void {
  if (signal.aborted) {
    throw abortError(signal);
  }
}

export async function send(
  config: ResolvedConfig,
  path: string,
  options: RequestOptions,
  signal: AbortSignal,
  requestId: string,
): Promise<CompletedResponse> {
  throwIfSignalAborted(signal);
  if (options.body !== undefined && options.rawBody !== undefined) {
    throw new ValidationError('request cannot contain both JSON and binary bodies');
  }
  let body: string | Blob | undefined = options.rawBody;
  if (options.body !== undefined) {
    try {
      body = JSON.stringify(options.body);
    } catch (cause) {
      throw new ValidationError('request body could not be encoded as JSON', { cause });
    }
    if (body === undefined) {
      throw new ValidationError('request body could not be encoded as JSON');
    }
  }
  const headers = await headersFor(config, options.headers, { requestId });
  throwIfSignalAborted(signal);
  const url = urlOf(config, path);
  options.beforeDispatch?.();
  const response = await config.fetch(url, {
    method: options.method ?? 'GET',
    headers,
    credentials: config.cookies
      ? config.baseUrl === '' || config.baseUrl.startsWith('/')
        ? (options.credentials ?? 'include')
        : 'include'
      : 'omit',
    body,
    signal,
    ...(options.cache === undefined ? {} : { cache: options.cache }),
    ...(options.redirect === undefined ? {} : { redirect: options.redirect }),
    ...(options.referrerPolicy === undefined ? {} : { referrerPolicy: options.referrerPolicy }),
  });
  throwIfSignalAborted(signal);
  const metadata = await observeResponse(config, response);
  throwIfSignalAborted(signal);
  return { response, metadata };
}

export async function requireSuccess(
  response: Response,
  expected: number | readonly number[] | undefined,
  signal?: AbortSignal,
  requestId?: string,
): Promise<void> {
  if (!response.ok) {
    throw await errorFromResponse(response, signal, requestId);
  }
  if (expected === undefined) {
    return;
  }
  const statuses = typeof expected === 'number' ? [expected] : expected;
  if (!statuses.includes(response.status)) {
    throw new ProtocolError(
      `operation expected HTTP ${statuses.join(' or ')} but received ${String(response.status)}`,
    );
  }
}

/** Decode one RFC 9457-style failure without inferring types from prose. */
export async function errorFromResponse<T = never>(
  response: Response,
  signal?: AbortSignal,
  requestId = responseRequestId(response),
  decodeReceipt?: (status: number, body: unknown) => T | undefined,
): Promise<ApiError | ProtocolError | T> {
  const text = await readText(response, signal);
  let raw: unknown;
  try {
    raw = JSON.parse(text);
  } catch {
    const { status } = response;
    const message = `HTTP ${String(status)} did not carry a machine-readable problem document`;
    // Proxy error bodies and parse diagnostics can contain private upstream data.
    if ([429, 502, 503, 504].includes(status)) {
      return new ApiError(status, message, undefined, requestId, retryAfterMilliseconds(response));
    }
    return new ProtocolError(message);
  }
  const receipt = decodeReceipt?.(response.status, raw);
  const outcome = receipt === undefined ? errorFromBody(response, raw, requestId) : receipt;
  if (receipt !== undefined || outcome instanceof SandboxFundingError) {
    try {
      rejectDuplicateJsonKeys(text);
    } catch (cause) {
      if (cause instanceof ProtocolError) return cause;
      throw cause;
    }
  }
  return outcome;
}

function messageOf(cause: unknown): string {
  return cause instanceof Error ? cause.message : String(cause);
}
