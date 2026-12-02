import type { ResolvedConfig } from '../config.js';
import { ApiError, ProtocolError } from '../errors.js';
import {
  readJsonBody,
  requireSuccess,
  send,
  withDeadline,
  type OperationOptions,
} from '../http.js';
import {
  array,
  boolean,
  enumeration,
  nullable,
  object,
  optional,
  record,
  text,
  type Output,
} from '../schema.js';

const services = enumeration('agent-manager', 'event-gateway');
export type EffectiveConfigService = Output<typeof services>;

const settingName = matching(/^[A-Za-z0-9_.-]{1,100}$/, 'expected a setting name');
const hash = matching(/^sha256:[a-f0-9]{64}$/, 'expected a snapshot digest');
const floatBits = {
  f32: /^[a-f0-9]{8}$/,
  f64: /^[a-f0-9]{16}$/,
};
const parseKind = enumeration(
  'bool',
  'integer',
  'duration_ns',
  'f32',
  'f64',
  'enum',
  'http_origin',
  'http_origin_list',
  'secret',
  'bundle',
  'optional_bool',
  'optional_integer',
  'optional_duration_ns',
  'optional_f32',
  'optional_f64',
  'optional_enum',
  'optional_http_origin',
  'optional_http_origin_list',
);
const rowMetadata = object({
  name: settingName,
  kind: parseKind,
  state: enumeration('effective', 'not_applicable', 'ignored_compat', 'deferred'),
  source: nullable(enumeration('default', 'env', 'feature_bundle', 'standalone_override')),
  redacted: boolean,
  via: optional(
    enumeration('secret_file', 'derived', 'feature_switches', 'repository_runtime_images'),
  ),
  bundle: optional(enumeration('CHRONO_FEATURE_SWITCHES', 'CHRONO_REPOSITORY_RUNTIME_IMAGES')),
  depends_on: optional(array(settingName)),
});

function matching(pattern: RegExp, message: string) {
  return (value: unknown): string => {
    const parsed = text(value);
    if (!pattern.test(parsed)) throw new ProtocolError(message);
    return parsed;
  };
}

function origin(value: unknown): string {
  const parsed = matching(/^https?:\/\/[a-zA-Z0-9.:[\]-]+\/?$/i, 'expected a public origin')(value);
  try {
    new URL(parsed);
  } catch {
    throw new ProtocolError('expected a public origin');
  }
  return parsed;
}

type DisplayValue = boolean | string | readonly string[] | null;

function publicValue(kind: EffectiveConfigRowMetadata['kind'], value: unknown): DisplayValue {
  if (value === null && kind.startsWith('optional_')) return null;
  switch (kind.replace(/^optional_/, '')) {
    case 'bool':
      return boolean(value);
    case 'integer':
      return matching(/^-?(0|[1-9][0-9]{0,19})$/, 'expected an integer string')(value);
    case 'duration_ns':
      return matching(/^(0|[1-9][0-9]{0,38})$/, 'expected a duration string')(value);
    case 'f32':
      return matching(floatBits.f32, 'expected 32-bit float bits')(value);
    case 'f64':
      return matching(floatBits.f64, 'expected 64-bit float bits')(value);
    case 'enum':
      return matching(/^[A-Za-z0-9_.-]{1,32}$/, 'expected a setting label')(value);
    case 'http_origin':
      return origin(value);
    case 'http_origin_list':
      return array(origin)(value);
    case 'bundle':
      if (value === '[EXPANDED]') return value;
  }
  throw new ProtocolError('expected a public setting value');
}

type EffectiveConfigRowMetadata = Output<typeof rowMetadata>;

export type EffectiveConfigRow = EffectiveConfigRowMetadata & { readonly value: DisplayValue };

const maskedValue = '[REDACTED]';
function row(value: unknown): EffectiveConfigRow {
  const parsed = rowMetadata(value);
  if (parsed.kind === 'secret' || parsed.redacted)
    return { ...parsed, redacted: true, value: maskedValue };
  const raw = record(value).value;
  if (parsed.state !== 'effective') {
    if (raw !== null || parsed.source !== null) throw new ProtocolError('invalid inactive setting');
    return { ...parsed, value: null };
  }
  if (parsed.source === null) throw new ProtocolError('effective setting has no source');
  return { ...parsed, value: publicValue(parsed.kind, raw) };
}

const snapshot = object({
  service: services,
  captured_at: matching(/^\d{4}-\d\d-\d\dT\d\d:\d\d:\d\d(?:\.\d+)?Z$/, 'expected a UTC timestamp'),
  effective_hash: hash,
  fingerprint: hash,
  registry_hash: hash,
  hash_complete: boolean,
  settings: array(row),
  effects: array(row),
});

export type EffectiveConfigSnapshot = Output<typeof snapshot>;

export function parseEffectiveConfig(value: unknown, service: EffectiveConfigService) {
  if (record(value).schema_version !== 1)
    throw new ProtocolError('unsupported startup configuration schema');
  const parsed = snapshot(value);
  if (parsed.service !== service || !Number.isFinite(Date.parse(parsed.captured_at)))
    throw new ProtocolError('invalid startup configuration metadata');
  const names = [...parsed.settings, ...parsed.effects].map((setting) => setting.name);
  if (new Set(names).size !== names.length)
    throw new ProtocolError('startup configuration contains duplicate setting names');
  return parsed;
}

const snapshotPaths: Record<EffectiveConfigService, string> = {
  'agent-manager': '/api/v1/admin/effective-config',
  'event-gateway': '/api/event-gateway/v1/admin/effective-config',
};

export function readEffectiveConfig(
  config: ResolvedConfig,
  service: EffectiveConfigService,
  options: OperationOptions,
) {
  return withDeadline(config, options, async (signal, requestId) => {
    const { response, metadata } = await send(
      config,
      snapshotPaths[service],
      { cache: 'no-store', redirect: 'error' },
      signal,
      requestId,
    );
    try {
      await requireSuccess(response, 200, signal, metadata.requestId);
    } catch (error) {
      // Gateway uses the generic provider code for both missing snapshots and transient failures.
      if (
        service === 'event-gateway' &&
        error instanceof ApiError &&
        error.status === 503 &&
        error.code === 'provider_unavailable' &&
        error.problemDetail === 'effective_config_unavailable'
      )
        throw new ApiError(
          error.status,
          'Startup snapshot is unavailable',
          'effective_config_unavailable',
          error.requestId,
          error.retryAfterMs,
          error.extensions,
          error.statusLink,
          error.problemType,
          error.problemDetail,
        );
      // Proxy refusals and older services may return these statuses without a problem body.
      if (error instanceof ProtocolError && [401, 403, 404].includes(response.status))
        throw new ApiError(
          response.status,
          'Startup snapshot request refused',
          undefined,
          metadata.requestId,
        );
      throw error;
    }
    return parseEffectiveConfig(await readJsonBody(response, signal, false), service);
  });
}
