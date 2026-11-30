import { customUsesHmac, object, records, text, type Fields } from './model';

export function hmacSecretMessage(value: unknown): string | undefined {
  const secret = text(value);
  if (!secret) return 'Enter the HMAC secret as standard base64.';
  if (secret.length > 4096) return 'Use at most 4,096 base64 characters.';
  try {
    if (btoa(atob(secret)) === secret) return undefined;
  } catch {
    // The message never includes the supplied secret.
  }
  return 'Use standard base64 with its required padding and no spaces or line breaks.';
}

export function hmacKeyIdMessage(value: unknown): string | undefined {
  const id = text(value);
  const size = new TextEncoder().encode(id).length;
  if (size === 0 || size > 512) return 'Use a key ID containing 1–512 UTF-8 bytes.';
  if (/^\p{White_Space}|\p{White_Space}$/u.test(id))
    return 'Remove leading or trailing whitespace from the key ID.';
  return undefined;
}

export function hmacCredentialIdMessage(
  value: unknown,
  rows: readonly Fields[],
  index: number,
): string | undefined {
  return (
    hmacKeyIdMessage(value) ??
    (rows.some((row, other) => other !== index && text(row.key_id) === text(value))
      ? 'Use a different key ID for each HMAC credential.'
      : undefined)
  );
}

export function hmacReferenceMessage(
  value: unknown,
  credentials: Fields,
  create: boolean,
): string | undefined {
  const invalid = hmacKeyIdMessage(value);
  if (invalid) return invalid;
  if (!create && credentials.replace_hmac !== true) return undefined;
  return records(credentials.hmac_secrets).some((row) => text(row.key_id) === text(value))
    ? undefined
    : 'Add an HMAC credential with this exact key ID, or choose an ID from the supplied credentials.';
}

export function validateHmacCredentials(draft: Fields, values: Fields, create: boolean): void {
  // An omitted edit retains the server's secret list; its contents are not returned to the UI.
  if (!create && values.replace_hmac !== true) return;
  const rows = records(values.hmac_secrets);
  for (const [index, row] of rows.entries()) {
    const keyMessage = hmacCredentialIdMessage(row.key_id, rows, index);
    if (keyMessage) throw new Error(`/credentials/hmac_secrets/${index}/key_id: ${keyMessage}`);
    const secretMessage = hmacSecretMessage(row.secret);
    if (secretMessage)
      throw new Error(`/credentials/hmac_secrets/${index}/secret: ${secretMessage}`);
  }
  for (const [index, source] of records(draft.sources).entries()) {
    if (draft.connection_ref || !customUsesHmac(source)) continue;
    const message = hmacReferenceMessage(object(source.auth).key_id, values, create);
    if (message) throw new Error(`/sources/${index}/auth/key_id: ${message}`);
  }
  for (const [index, sink] of records(object(draft.reply).sinks).entries()) {
    if (sink.type !== 'result_webhook') continue;
    const message = hmacReferenceMessage(sink.hmac_key_id, values, create);
    if (message) throw new Error(`/reply/sinks/${index}/hmac_key_id: ${message}`);
  }
}
