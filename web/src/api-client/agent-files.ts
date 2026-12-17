import type { ResolvedConfig } from './config.js';
import { agentEnvironment } from './agent-environment.js';
import { ApiError, ProtocolError, ValidationError } from './errors.js';
import {
  readBytes,
  requestBytes,
  requestDecoded,
  type OperationOptions,
  type RequestOptions,
} from './http.js';
import { input, query, read, segment } from './resources.js';
import {
  array,
  boolean,
  enumeration,
  integer,
  nullable,
  object,
  optional,
  text,
  type Output,
} from './schema.js';

const MAX_BYTES = 32 * 1024 * 1024;
const MAX_ENCODED_BYTES = Math.ceil(MAX_BYTES / 3) * 4;
// The server permits 1,024 UTF-8 path bytes. Each may take six JSON bytes
// when escaped, with room left for the digest, size, and object fields.
const FILE_CONTENT_ENVELOPE_BYTES = 6 * 1024 + 512;
export const agentFileEntry = object({
  path: text,
  name: text,
  kind: enumeration('file', 'directory', 'symlink'),
  size_bytes: integer,
  sha256: optional(text),
  hidden: boolean,
});
export const agentFileList = object({ path: text, entries: array(agentFileEntry) });
export const agentFileContent = object({
  path: text,
  size_bytes: integer,
  sha256: text,
  content_base64: text,
});
export const agentFileWrite = object({
  path: text,
  content_base64: text,
  expected_sha256: optional(text),
  directory: optional(boolean),
});
export const agentFileRename = object({ path: text, new_path: text });
export const agentFileMutation = object({
  path: text,
  size_bytes: nullable(integer),
  sha256: nullable(text),
  deleted: nullable(boolean),
});
export type AgentFileEntry = Output<typeof agentFileEntry>;
export type AgentFileList = Output<typeof agentFileList>;
export type AgentFileContent = Output<typeof agentFileContent>;
export type AgentFileWrite = Output<typeof agentFileWrite>;
export type AgentFileRename = Output<typeof agentFileRename>;
export type AgentFileMutation = Output<typeof agentFileMutation>;

interface AgentFileOptions extends OperationOptions {
  readonly browserRequest?: boolean;
}

function fileOptions(options: AgentFileOptions): RequestOptions {
  return options.browserRequest
    ? { ...options, cache: 'no-store', credentials: 'same-origin' }
    : options;
}

/** Persistent /home files. Paths are relative; every request rechecks current access. */
export class AgentFiles {
  constructor(private readonly config: ResolvedConfig) {}
  async environment(agentId: string, options: OperationOptions = {}, recovery = false) {
    const value = await read(
      this.config,
      query(`/api/v1/agents/${segment(agentId)}/environment`, {
        computer_recovery: recovery ? 'true' : undefined,
      }),
      agentEnvironment,
      options,
    );
    if (value.agent_id !== agentId) throw new ProtocolError('Agent environment identity changed.');
    return value;
  }
  /** List one directory lazily. An empty path names /home; dotfiles are included. */
  list(agentId: string, path = '', options: AgentFileOptions = {}) {
    return read(
      this.config,
      query(this.path(agentId, '/tree'), { path }),
      agentFileList,
      fileOptions(options),
    );
  }
  /** Read bounded base64 content; omitted maxBytes uses the server's preview bound. */
  async read(
    agentId: string,
    path: string,
    options: AgentFileOptions & {
      readonly maxBytes?: number;
      readonly decodeFailure?: RequestOptions['decodeFailure'];
    } = {},
  ) {
    if (
      options.maxBytes !== undefined &&
      (!Number.isSafeInteger(options.maxBytes) ||
        options.maxBytes < 1 ||
        options.maxBytes > MAX_BYTES)
    )
      throw new ValidationError('maxBytes must be between 1 and 32 MiB');
    const bytes = await requestBytes(
      this.config,
      query(this.path(agentId, '/content'), { path, max_bytes: options.maxBytes }),
      { ...fileOptions(options), decodeFailure: options.decodeFailure, expectedStatus: 200 },
      Math.ceil((options.maxBytes ?? MAX_BYTES) / 3) * 4 + FILE_CONTENT_ENVELOPE_BYTES,
    );
    let value: unknown;
    try {
      value = JSON.parse(new TextDecoder('utf-8', { fatal: true }).decode(bytes)) as unknown;
    } catch (cause) {
      throw new ProtocolError('file response was not valid JSON', { cause });
    }
    return agentFileContent(value);
  }
  /** Download at most 32 MiB as bytes without interpreting or executing file content. */
  download(
    agentId: string,
    path: string,
    options: AgentFileOptions & { readonly requireOctetStream?: boolean } = {},
  ) {
    const pathWithQuery = query(this.path(agentId, '/download'), { path });
    if (!options.requireOctetStream)
      return requestBytes(
        this.config,
        pathWithQuery,
        { ...options, expectedStatus: 200 },
        MAX_BYTES,
      );
    return requestDecoded(
      this.config,
      pathWithQuery,
      {
        ...fileOptions(options),
        redirect: 'error',
        headers: { Accept: 'application/octet-stream' },
      },
      async (response, signal) => {
        const mime = response.headers.get('content-type')?.split(';', 1)[0]?.trim().toLowerCase();
        if (response.status !== 200 || mime !== 'application/octet-stream') {
          // Discard an unexpected response without waiting for the remote body.
          void response.body?.cancel().catch(() => undefined);
          throw new ApiError(response.status, 'Invalid file download.', 'invalid_file_download');
        }
        return readBytes(response, signal, MAX_BYTES);
      },
    );
  }
  /** Create-only without expected_sha256; otherwise compare-and-swap the last read version. */
  write(agentId: string, body: AgentFileWrite, options: AgentFileOptions = {}) {
    input(agentFileWrite, body);
    if (body.content_base64.length > MAX_ENCODED_BYTES)
      throw new ValidationError('file content exceeds 32 MiB');
    return read(this.config, this.path(agentId), agentFileMutation, {
      ...fileOptions(options),
      method: 'POST',
      body,
    });
  }
  /** Rename a file within its directory. The server refuses an existing destination. */
  async rename(agentId: string, body: AgentFileRename, options: AgentFileOptions = {}) {
    input(agentFileRename, body);
    const receipt = await read(this.config, this.path(agentId, '/rename'), agentFileRename, {
      ...fileOptions(options),
      method: 'POST',
      body,
    });
    if (receipt.path !== body.path || receipt.new_path !== body.new_path)
      throw new ProtocolError('Agent Manager did not confirm this file rename.');
    return receipt;
  }
  /** Remove exactly one path. Recursive directory removal must be explicit. */
  remove(agentId: string, path: string, recursive = false, options: AgentFileOptions = {}) {
    return read(
      this.config,
      query(this.path(agentId), { path, recursive: recursive ? 'true' : undefined }),
      agentFileMutation,
      { ...fileOptions(options), method: 'DELETE' },
    );
  }
  private path(agentId: string, suffix = '') {
    return `/api/v1/agents/${segment(agentId)}/files${suffix}`;
  }
}
