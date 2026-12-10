import { addIssue, throwFirst, type RuleIssue } from './issues';
import {
  customUsesHmac,
  object,
  producerCredentialKeys,
  records,
  text,
  type EditorSection,
  type Fields,
} from '../../channelForm/model';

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
  retained = false,
): string | undefined {
  if (retained && !create && credentials.replace_hmac !== true) return undefined;
  const invalid = hmacKeyIdMessage(value);
  if (invalid) return invalid;
  if (!create && credentials.replace_hmac !== true) return undefined;
  return records(credentials.hmac_secrets).some((row) => text(row.key_id) === text(value))
    ? undefined
    : 'Add an HMAC credential with this exact key ID, or choose an ID from the supplied credentials.';
}

export function hmacReferenceErrors(
  draft: Fields,
  values: Fields,
  create: boolean,
  saved?: Fields,
) {
  const errors = new Map<string, string>();
  const savedSources = records(saved?.sources).filter(customUsesHmac);
  const savedSinks = records(object(saved?.reply).sinks).filter(
    (sink) => sink.type === 'result_webhook',
  );
  for (const [index, source] of records(draft.sources).entries()) {
    if (draft.connection_ref || !customUsesHmac(source)) continue;
    const key = object(source.auth).key_id;
    const match = savedSources.findIndex((old) => object(old.auth).key_id === key);
    if (match !== -1) savedSources.splice(match, 1);
    const message = hmacReferenceMessage(key, values, create, match !== -1);
    if (message) errors.set(`/sources/${index}/auth/key_id`, message);
  }
  for (const [index, sink] of records(object(draft.reply).sinks).entries()) {
    if (sink.type !== 'result_webhook') continue;
    const match = savedSinks.findIndex(
      (old) => old.url === sink.url && old.hmac_key_id === sink.hmac_key_id,
    );
    // Each saved destination can preserve just one occurrence of the exact URL and ID.
    if (match !== -1) savedSinks.splice(match, 1);
    const message = hmacReferenceMessage(sink.hmac_key_id, values, create, match !== -1);
    if (message) errors.set(`/reply/sinks/${index}/hmac_key_id`, message);
  }
  return errors;
}

export function hmacIssues(
  draft: Fields,
  values: Fields,
  create: boolean,
  saved?: Fields,
): RuleIssue[] {
  const issues: RuleIssue[] = [];
  const rows = create || values.replace_hmac === true ? records(values.hmac_secrets) : [];
  for (const [index, row] of rows.entries()) {
    const keyMessage = hmacCredentialIdMessage(row.key_id, rows, index);
    addIssue(issues, `/credentials/hmac_secrets/${index}/key_id`, keyMessage);
    const secretMessage = hmacSecretMessage(row.secret);
    addIssue(issues, `/credentials/hmac_secrets/${index}/secret`, secretMessage);
  }
  for (const [path, message] of hmacReferenceErrors(draft, values, create, saved))
    issues.push({ path, message });
  return issues;
}

export function validateHmacCredentials(
  draft: Fields,
  values: Fields,
  create: boolean,
  saved?: Fields,
) {
  throwFirst(hmacIssues(draft, values, create, saved));
}

export function nodeCredentials(values: Fields, section: EditorSection, draft: Fields): Fields {
  if (section.kind === 'producer' && draft.connection_ref) return {};
  const keys =
    section.kind === 'consumer'
      ? ['agent_key']
      : section.kind === 'channel'
        ? ['replace_hmac', 'hmac_secrets']
        : producerCredentialKeys(object(records(draft.sources)[section.index]));
  return Object.fromEntries(Object.entries(values).filter(([key]) => keys.includes(key)));
}
