import type { ResolvedConfig } from './config.js';
import { requestVoid, type OperationOptions } from './http.js';
import { command, identity, query, read, segment, type CommandOptions } from './resources.js';
import { array, boolean, enumeration, integer, nullable, object, tagged, text } from './schema.js';

const inbox = '/api/v1/notifications';
const administration = '/api/v1/admin/notifications';
const link = tagged(
  {
    sandbox: object({ kind: enumeration('sandbox'), id: text }),
    agent: object({ kind: enumeration('agent'), id: text }),
    platform_settings: object({ kind: enumeration('platform_settings') }),
    usage: object({ kind: enumeration('usage') }),
  },
  'kind',
);
const notification = object({
  id: text,
  text,
  read: boolean,
  link: nullable(link),
});
const page = object({
  items: array(notification),
  unread_count: integer,
  watermark: nullable(text),
  next: nullable(text),
});
const preview = object({ id: text, recipients: integer, expires_at: integer });
const sent = object({ id: text });

export type InboxNotification = ReturnType<typeof notification>;
export type NotificationLink = NonNullable<InboxNotification['link']>;
export type NotificationAudience =
  { readonly kind: 'direct'; readonly recipient: string } | { readonly kind: 'broadcast' };

export class Notifications {
  constructor(private readonly config: ResolvedConfig) {}

  list(cursor?: string, options: OperationOptions = {}) {
    return read(this.config, query(inbox, { cursor }), page, {
      ...options,
      cache: 'no-store',
      requireJson: true,
    });
  }

  open(id: string, options: OperationOptions = {}) {
    return read(this.config, `${inbox}/${segment(id)}`, identity(notification, id), {
      ...options,
      cache: 'no-store',
      requireJson: true,
    });
  }

  markRead(id: string, options: OperationOptions = {}) {
    return requestVoid(this.config, `${inbox}/${segment(id)}/read`, {
      ...options,
      method: 'PUT',
      expectedStatus: 204,
    });
  }

  markAllRead(watermark: string, options: OperationOptions = {}) {
    return requestVoid(this.config, `${inbox}/read-all`, {
      ...options,
      method: 'POST',
      expectedStatus: 204,
      body: { watermark },
    });
  }

  present(id: string, options: OperationOptions = {}) {
    return requestVoid(this.config, `${inbox}/${segment(id)}/presentation`, {
      ...options,
      method: 'PUT',
      expectedStatus: 204,
    });
  }

  preview(target: NotificationAudience, options: OperationOptions = {}) {
    return read(this.config, `${administration}/preview`, preview, {
      ...options,
      method: 'POST',
      body: { target },
      requireJson: true,
    });
  }

  send(
    message: {
      readonly preview_id: string;
      readonly target: NotificationAudience;
      readonly text: string;
      readonly link?: Exclude<NotificationLink, { kind: 'usage' }> | null;
    },
    options: CommandOptions,
  ) {
    return read(this.config, administration, sent, {
      ...command(options),
      method: 'POST',
      expectedStatus: 201,
      body: message,
      requireJson: true,
    });
  }

  withdraw(id: string, options: CommandOptions) {
    return read(this.config, `${administration}/${segment(id)}/withdraw`, identity(sent, id), {
      ...command(options),
      method: 'POST',
      requireJson: true,
    });
  }
}
