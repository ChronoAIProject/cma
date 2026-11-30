import { object, records, type Fields } from './model';

export const maxMcpServerUrlBytes = 4096;
export const mcpServerUrlErrorMessage =
  'Enter an absolute HTTPS URL with a valid host (for example, https://tools.example/mcp).';
export const mcpServerUrlLengthErrorMessage = 'Enter an absolute HTTPS URL of at most 4,096 bytes.';

const utf8Bytes = (value: string) => new TextEncoder().encode(value).length;
const forbiddenCharacters = /[\s\p{Cc}\\]/u;
const domainLabel = /^[a-z0-9](?:[a-z0-9_-]*[a-z0-9])?$/;

function validHostname(hostname: string): boolean {
  if (!hostname) return false;
  if (hostname.startsWith('[') && hostname.endsWith(']')) return true;
  const host = hostname.endsWith('.') ? hostname.slice(0, -1) : hostname;
  if (!host || host.length > 253) return false;
  return host
    .split('.')
    .every((label) => label.length >= 1 && label.length <= 63 && domainLabel.test(label));
}

export function mcpServerUrlError(value: unknown): string | undefined {
  if (typeof value !== 'string' || !value) return mcpServerUrlErrorMessage;
  if (utf8Bytes(value) > maxMcpServerUrlBytes) return mcpServerUrlLengthErrorMessage;
  if (!value.startsWith('https://') || forbiddenCharacters.test(value))
    return mcpServerUrlErrorMessage;
  const rest = value.slice('https://'.length);
  const authority = rest.split(/[/?#]/, 1)[0] ?? '';
  if (!authority || authority.startsWith('@')) return mcpServerUrlErrorMessage;
  try {
    const parsed = new URL(value);
    if (parsed.protocol !== 'https:' || !validHostname(parsed.hostname))
      return mcpServerUrlErrorMessage;
    return undefined;
  } catch {
    return mcpServerUrlErrorMessage;
  }
}

export function hasInvalidMcpServerUrl(profile: Fields): boolean {
  return records(object(profile.context).mcp_servers).some((server) =>
    Boolean(mcpServerUrlError(server.url)),
  );
}

export function validateMcpServerUrls(draft: Fields): void {
  records(object(object(draft.profile).context).mcp_servers).forEach((server, index) => {
    const message = mcpServerUrlError(server.url);
    if (message) throw new Error(`/profile/context/mcp_servers/${index}/url: ${message}`);
  });
}
