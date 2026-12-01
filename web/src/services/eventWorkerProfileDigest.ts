import { EventWorkerProfileSchema, type EventWorkerProfile } from '../api-client/cmaeg/types';

const utf8 = new TextEncoder();
const maxUnsigned = 2n ** 64n - 1n;
const maxNegativeMagnitude = 2n ** 63n;

function compareBytes(left: Uint8Array, right: Uint8Array) {
  for (let index = 0; index < Math.min(left.length, right.length); index++) {
    const difference = left[index]! - right[index]!;
    if (difference !== 0) return difference;
  }
  return left.length - right.length;
}

// Match the gateway's serde_json representation of the JSON number we send.
// Its default decoder retains integer tokens and parses floating tokens as a
// u64 significand scaled by a power of ten before writing their shortest form.
function canonicalNumber(value: number): string {
  const wire = JSON.stringify(value);
  const [mantissa, wireExponent] = wire.split('e');
  const negative = value < 0;
  const [whole, fraction] = mantissa!.replace(/^-/, '').split('.');
  let significand = BigInt(whole! + (fraction ?? ''));
  if (
    fraction === undefined &&
    wireExponent === undefined &&
    significand <= (negative ? maxNegativeMagnitude : maxUnsigned)
  )
    return wire;

  let exponent = Number(wireExponent ?? 0) - (fraction?.length ?? 0);
  while (significand > maxUnsigned) {
    significand /= 10n;
    exponent++;
  }
  let magnitude = Number(significand);
  // The decoder scales subnormal exponents in two steps to keep the divisor finite.
  if (exponent < -308) {
    magnitude /= 1e308;
    exponent += 308;
  }
  const scale = Number('1e' + Math.abs(exponent));
  const number = negative ? -1 : 1;
  const decoded = number * (exponent < 0 ? magnitude / scale : magnitude * scale);
  if (!Number.isFinite(decoded)) throw new Error('Profile number is outside the gateway range.');

  const scientific = decoded.toExponential();
  const decimalExponent = Number(scientific.split('e')[1]);
  if (decimalExponent < -5 || decimalExponent > 15) return scientific;
  if (Object.is(decoded, -0)) return '-0.0';
  return Number.isInteger(decoded) ? decoded.toString() + '.0' : decoded.toString();
}

function canonicalJson(value: unknown): string {
  if (typeof value === 'number') return canonicalNumber(value);
  if (typeof value === 'string') {
    if (/[\uD800-\uDFFF]/u.test(value)) throw new Error('Profile contains invalid Unicode.');
    return JSON.stringify(value);
  }
  if (Array.isArray(value)) return '[' + value.map(canonicalJson).join(',') + ']';
  if (value && typeof value === 'object') {
    // Rust sorts keys by UTF-8 bytes. Emit members directly because JS objects
    // always enumerate integer-like keys first, regardless of insertion order.
    const entries = Object.entries(value).map(([key, item]) => ({
      key,
      item,
      bytes: utf8.encode(key),
    }));
    entries.sort((left, right) => compareBytes(left.bytes, right.bytes));
    return (
      '{' +
      entries.map(({ key, item }) => canonicalJson(key) + ':' + canonicalJson(item)).join(',') +
      '}'
    );
  }
  return JSON.stringify(value);
}

/** Mirror EventWorkerProfile::digest for the profile projected by the SDK. */
export async function eventWorkerProfileDigest(input: EventWorkerProfile): Promise<string> {
  const profile = EventWorkerProfileSchema(input);
  const normalized = {
    ...profile,
    environment: profile.environment ?? undefined,
    metadata: { ...profile.metadata, description: profile.metadata.description ?? '' },
    permission: { ...profile.permission, service_scope: profile.permission.service_scope ?? [] },
    context: {
      mcp_servers: profile.context.mcp_servers ?? [],
      system_prompt: profile.context.system_prompt ?? '',
      skills: (profile.context.skills ?? []).map((skill) => ({
        ...skill,
        version: skill.version ?? undefined,
      })),
    },
  };
  // Hash the JSON representation used by the transport, including omitted optionals.
  const json: unknown = JSON.parse(JSON.stringify(normalized));
  const digest = await globalThis.crypto.subtle.digest('SHA-256', utf8.encode(canonicalJson(json)));
  return (
    'sha256:' +
    Array.from(new Uint8Array(digest), (byte) => byte.toString(16).padStart(2, '0')).join('')
  );
}
