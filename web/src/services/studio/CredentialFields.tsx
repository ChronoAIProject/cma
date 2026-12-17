import { createContext, useContext, type ReactNode } from 'react';
import { Button } from '../../ui/Button';
import { Section, TextField, Toggle } from './FieldControls';
import { useValidationPath } from './FieldIssues';
import type { Fields } from '../channelForm/model';
import {
  hmacCredentialIdMessage,
  hmacReferenceErrors,
  hmacSecretMessage,
} from './contracts/credentials';
import { bind, rows, type EditorFields } from './StudioFields';

const HmacErrors = createContext<ReadonlyMap<string, string> | undefined>(undefined);

export function HmacCredentialsScope({
  draft,
  value,
  create,
  saved,
  children,
}: {
  draft: Fields;
  value: Fields;
  create: boolean;
  saved?: Fields;
  children: ReactNode;
}) {
  return (
    <HmacErrors value={hmacReferenceErrors(draft, value, create, saved)}>{children}</HmacErrors>
  );
}

export function useHmacReferenceError(path: string) {
  const errors = useContext(HmacErrors);
  const absolutePath = useValidationPath(path);
  return absolutePath ? errors?.get(absolutePath) : undefined;
}

const labels: Record<string, string> = {
  agent_key: 'Provider agent key',
  channel_key: 'NyxID channel key',
  telegram_bot_token: 'Telegram bot token',
  discord_bot_token: 'Discord bot token',
  telegram_webhook_secret: 'Telegram webhook secret',
  'native_lark/app_secret': 'App secret',
  'native_lark/encrypt_key': 'Encrypt Key',
  'native_lark/verification_token': 'Verification Token',
  'whatsapp/app_secret': 'Meta app secret',
  'whatsapp/access_token': 'Meta access token',
  'whatsapp/verify_token': 'Webhook verification token',
};
const nativeLarkKeys = [
  'native_lark/app_secret',
  'native_lark/encrypt_key',
  'native_lark/verification_token',
];
const whatsappKeys = ['whatsapp/app_secret', 'whatsapp/access_token', 'whatsapp/verify_token'];

export function SourceCredentials(
  props: EditorFields & { keys: readonly string[]; create?: boolean; hmac?: boolean },
) {
  const { keys, hmac } = props;
  if (keys.includes('native_lark'))
    return <CredentialsFields {...props} keys={nativeLarkKeys} title="Lark / Feishu credentials" />;
  if (keys.includes('whatsapp'))
    return <CredentialsFields {...props} keys={whatsappKeys} title="WhatsApp credentials" />;
  if (keys.length || hmac) return <CredentialsFields {...props} title="Producer credentials" />;
}

export function CredentialsFields({
  value,
  onChange,
  title,
  keys,
  create = false,
  hmac = false,
}: EditorFields & {
  title: string;
  keys: readonly string[];
  create?: boolean;
  hmac?: boolean;
}) {
  const field = bind({ value, onChange }, '/credentials');
  const hmacRows = rows(value.hmac_secrets, field('/hmac_secrets', '').onChange);
  return (
    <Section title={title}>
      <p className="channel-field-hint">
        {create
          ? 'Credentials are sent securely when you create this channel.'
          : 'Leave fields empty to keep saved credentials. Enter a value only to replace it.'}{' '}
        Saved secret values are never displayed.
      </p>
      {keys.map((key) => (
        <TextField
          key={key}
          {...field(`/${key}`, labels[key] ?? key)}
          secret
          required={create && (key === 'agent_key' || key.includes('/'))}
        />
      ))}
      {hmac && create && (
        <p className="channel-field-hint">
          Set the initial HMAC credentials. Each HMAC producer and result webhook destination must
          use one of these key IDs.
        </p>
      )}
      {hmac && !create && (
        <Toggle
          {...field('/replace_hmac', 'Replace HMAC credentials')}
          hint="This replaces the whole HMAC key list. Include every key you want to keep."
        />
      )}
      {hmac && (create || value.replace_hmac === true) && (
        <>
          {hmacRows.items.map((row, index) => (
            <Section key={index} title={`HMAC credential ${index + 1}`}>
              <TextField
                {...field(`/hmac_secrets/${index}/key_id`, `HMAC ${index + 1} key ID`)}
                validationMessage={hmacCredentialIdMessage(row.key_id, hmacRows.items, index)}
                required
              />
              <TextField
                {...field(`/hmac_secrets/${index}/secret`, `HMAC ${index + 1} secret`)}
                validationMessage={hmacSecretMessage(row.secret)}
                required
                secret
                hint="Standard base64, including required padding, up to 4,096 characters."
              />
              <Button variant="danger" size="sm" onClick={() => hmacRows.remove(index)}>
                Remove credential {index + 1}
              </Button>
            </Section>
          ))}
          <Button
            variant="outline"
            size="sm"
            onClick={() => hmacRows.add({ key_id: '', secret: '' })}
          >
            Add HMAC credential
          </Button>
        </>
      )}
    </Section>
  );
}
