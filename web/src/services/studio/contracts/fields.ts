import { addIssue, type RuleIssue } from './issues';
import { object, records, strings, text, type Fields } from '../../channelForm/model';

export const missingLarkAllowedSender = 'Add at least one allowed sender ID.';

export function providerSlugMessage(value: unknown) {
  const slug = text(value);
  return slug.length >= 1 && slug.length <= 32 && !/[^a-z0-9_]/.test(slug)
    ? undefined
    : 'Use 1–32 lowercase ASCII letters, digits or underscores.';
}

export function botIdMessage(value: unknown, platform: 'telegram' | 'discord') {
  const id = text(value);
  const maximum = platform === 'telegram' ? '9223372036854775807' : '18446744073709551615';
  return /^[1-9][0-9]*$/.test(id) &&
    (id.length < maximum.length || (id.length === maximum.length && id <= maximum))
    ? undefined
    : `Use a positive numeric bot ID without leading zeros, up to ${maximum}.`;
}
export function telegramUsernameMessage(value: unknown) {
  return !text(value) || /^[A-Za-z0-9_]{5,32}$/.test(text(value))
    ? undefined
    : 'Use 5–32 letters, numbers or underscores, without @.';
}
export function larkIdentityMessage(value: unknown, key: string) {
  const prefix = key === 'app_id' ? 'cli_' : key === 'bot_open_id' ? 'ou_' : '';
  return /^[A-Za-z0-9_-]{1,128}$/.test(text(value)) && text(value).startsWith(prefix)
    ? undefined
    : `Use 1–128 letters, numbers, underscores or hyphens${prefix ? `, starting with ${prefix}` : ''}.`;
}
export function connectorIssues(draft: Fields): RuleIssue[] {
  const issues: RuleIssue[] = [];
  records(draft.sources).forEach((source, index) => {
    const check = (path: string, message: string | undefined) => {
      addIssue(issues, `/sources/${index}/${path}`, message);
    };
    if (source.type === 'custom' && source.attachments != null) {
      const attachments = object(source.attachments);
      check('attachments/pointer', attachmentPathError(text(attachments.pointer)));
      strings(attachments.origins).forEach((origin, j) =>
        check(`attachments/origins/${j}`, validateAttachmentOrigin(origin)),
      );
    }
    if (source.type === 'telegram' || source.type === 'discord') {
      check('bot_id', botIdMessage(source.bot_id, source.type));
      if (source.type === 'telegram')
        check('bot_username', telegramUsernameMessage(source.bot_username));
    }
    if (source.type === 'native_lark') {
      const identity = object(source.identity);
      for (const key of ['app_id', 'tenant_key', 'bot_open_id'])
        check(`identity/${key}`, larkIdentityMessage(identity[key], key));
      const admission = object(source.admission);
      if (admission.type === 'allowlist') {
        const senders = strings(admission.sender_ids);
        if (!senders.length) check('admission', missingLarkAllowedSender);
        const blank = senders.findIndex((sender) => !sender.trim());
        if (blank !== -1) check(`admission/${blank}`, 'Enter a sender ID.');
      }
    }
  });
  return issues;
}

export const channelNameLimit = 'Use no more than 80 UTF-8 bytes.';

export function channelNameError(name: string) {
  if (!name) return 'Enter a channel name.';
  if (new TextEncoder().encode(name).length > 80) return channelNameLimit;
}

export const agentId = (value: unknown) => text(value).trim();

export function agentIdError(value: unknown) {
  if (!agentId(value)) return 'Enter an Agent ID.';
}

const reservedJsonKeys = new Set(['__proto__', 'constructor', 'prototype']);

export function writeJson(key: string, value: unknown): unknown {
  return reservedJsonKeys.has(key) ? undefined : value;
}

const privateDraftKeys = new Set([
  ...reservedJsonKeys,
  'secrets',
  'credentials',
  'app_secret',
  'agent_key',
  'channel_key',
  'access_token',
  'bot_token',
  'webhook_secret',
  'telegram_bot_token',
  'telegram_webhook_secret',
  'discord_bot_token',
  'agent_key_hash',
]);

// Browser storage never owns credentials, even inside opaque values.
export function persistableJson(value: unknown): unknown {
  if (Array.isArray(value)) return value.map(persistableJson);
  if (value !== null && typeof value === 'object')
    return Object.fromEntries(
      Object.entries(value).flatMap(([key, entry]) =>
        privateDraftKeys.has(key) ? [] : [[key, persistableJson(entry)]],
      ),
    );
  return value;
}

const attachmentOriginError = 'Enter an HTTPS origin without a path, such as https://example.org.';

export function validateAttachmentOrigin(value: string): string | undefined {
  try {
    const { protocol, origin, hostname } = new URL(value);
    // The Gateway matches the stored string against the serialized attachment origin.
    if (protocol !== 'https:' || origin !== value || hostname.length > 253) {
      return attachmentOriginError;
    }
    const validHost = hostname.startsWith('[') || /^[a-z0-9_-]+(\.[a-z0-9_-]+)*$/.test(hostname);
    return validHost ? undefined : attachmentOriginError;
  } catch {
    return attachmentOriginError;
  }
}

export function attachmentPathError(pointer: string) {
  if (!pointer) return 'Enter an attachment list path.';
  if (!pointer.startsWith('/')) return 'Start the attachment list path with /.';
}
