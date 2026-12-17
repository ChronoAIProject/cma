import type { ConversationMessage } from './model';

export function visibleUserMessage(content: string): string {
  const marker = '\n\nevent_ref: ';
  const index = content.lastIndexOf(marker);
  if (index <= 0) return content;
  const reference = content.slice(index + marker.length);
  const match = /^cmaeg1\.ev\.(0|[1-9]\d{0,2})\.[A-Za-z0-9_-]{38,}$/.exec(reference);
  if (match === null || match[0] !== reference || Number(match[1]) > 255 || reference.length > 4096)
    return content;
  return content.slice(0, index);
}

export function accessNotification(content: string) {
  const match =
    /^The owner approved service access request (aar_[a-f0-9]{64})\. The updated agent key has been delivered to this Sandbox with access to: ([A-Za-z0-9_-]{1,128}(?:, [A-Za-z0-9_-]{1,128})*)\. Continue the original task in this conversation and retry the service operation that needed access\. Do not print or reveal credentials\.$/.exec(
      content,
    );
  if (match?.[0] !== content) return undefined;
  const [, id, services] = match;
  if (!id || !services || /aar_[a-f0-9]{64}/.test(services)) return undefined;
  return { id, services };
}

export function isAccessNotificationMessage(message: ConversationMessage): boolean {
  return (
    message.role === 'user' &&
    !message.liveOnly &&
    message.sequence !== undefined &&
    accessNotification(message.content) !== undefined
  );
}

export interface ObservedAccessNotification {
  readonly afterSequence: number;
  readonly proposedServices: readonly string[];
  readonly label: string;
}

export interface AccessNotice {
  readonly requestId: string;
  readonly label: string;
}

export function accessNotificationRows(
  messages: readonly ConversationMessage[],
  requests: ReadonlyMap<string, ObservedAccessNotification> | undefined,
  historyLoading: boolean,
): ReadonlyMap<string, AccessNotice> {
  const rows = new Map<string, AccessNotice>();
  if (historyLoading || !requests?.size) return rows;
  const first = new Map<string, { id: string; sequence: number; label: string | undefined }>();
  for (const message of messages) {
    if (message.role !== 'user' || message.liveOnly || message.sequence === undefined) continue;
    const match = accessNotification(message.content);
    if (!match) continue;
    const request = requests.get(match.id);
    if (!request || message.sequence <= request.afterSequence) continue;
    const earlier = first.get(match.id);
    if (earlier && earlier.sequence <= message.sequence) continue;
    const deliveredServices = new Set(match.services.split(', '));
    const verified = request.proposedServices.every((id) => deliveredServices.has(id));
    first.set(match.id, {
      id: message.id,
      sequence: message.sequence,
      label: verified ? request.label : undefined,
    });
  }
  for (const [requestId, match] of first) {
    if (match.label !== undefined) rows.set(match.id, { requestId, label: match.label });
  }
  return rows;
}
