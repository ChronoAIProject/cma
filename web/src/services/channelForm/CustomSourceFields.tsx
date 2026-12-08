import { Button } from '../../ui/Button';
import { Choice, Section, StringList, TextField, Toggle } from './Fields';
import { object, optional, strings, text, type Fields } from './model';
import { useValidationPath } from './ValidationPath';
import { useHmacReferenceError } from './HmacCredentialsScope';

const attachmentOriginError = 'Enter an HTTPS origin without a path, such as https://example.org.';

function validateAttachmentOrigin(value: string): string | undefined {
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

export function CustomSourceFields({
  value,
  onChange,
  attachmentDescription,
}: {
  value: Fields;
  onChange: (v: Fields) => void;
  attachmentDescription?: string;
}) {
  const auth = object(value.auth),
    attachments = object(value.attachments);
  const attachmentPointer = text(attachments.pointer);
  const set = (key: string, next: unknown) => onChange(optional(value, key, next));
  const schemaPath = useValidationPath('schema');
  const hmacError = useHmacReferenceError('auth/key_id');
  return (
    <>
      <Section
        title="Custom event authentication"
        description="Choose how your application authenticates incoming HTTP events. The prompt template controls how event data is presented to the agent."
      >
        <Choice
          label="Authentication method"
          value={auth.type}
          options={[
            { value: 'hmac', label: 'HMAC signature' },
            { value: 'nyxid_key', label: 'NyxID agent key' },
          ]}
          onChange={(type) =>
            set('auth', type === 'hmac' ? { type, key_id: '' } : { type, key_hashes: [] })
          }
        />
        {auth.type === 'hmac' ? (
          <TextField
            path="auth/key_id"
            label="HMAC key ID"
            hint="Use the exact key ID from your HMAC credentials."
            validationMessage={hmacError}
            value={auth.key_id}
            onChange={(key_id) => set('auth', { ...auth, key_id })}
            required
          />
        ) : (
          <StringList
            label="Allowed key hashes"
            value={strings(auth.key_hashes)}
            onChange={(key_hashes) => set('auth', { ...auth, key_hashes })}
          />
        )}
        <TextField
          label="Prompt template"
          value={value.prompt_template}
          onChange={(v) => set('prompt_template', v || undefined)}
          multiline
        />
      </Section>
      <Section
        title="Event attachments"
        description={
          attachmentDescription ??
          'Allow attachments from approved HTTPS origins. What the agent can open depends on its connection and attachment support.'
        }
      >
        <Toggle
          label="Accept event attachments"
          value={value.attachments != null}
          onChange={(enabled) =>
            set('attachments', enabled ? { pointer: '/attachments', origins: [] } : undefined)
          }
        />
        {value.attachments != null ? (
          <>
            <TextField
              path="attachments/pointer"
              label="Attachment list path"
              value={attachmentPointer}
              onChange={(pointer) => set('attachments', { ...attachments, pointer })}
              required
              hint="Path inside event data, for example /attachments."
              validationMessage={
                !attachmentPointer
                  ? 'Enter an attachment list path.'
                  : !attachmentPointer.startsWith('/')
                    ? 'Start the attachment list path with /.'
                    : undefined
              }
            />
            <StringList
              path="attachments/origins"
              label="Allowed HTTPS origins"
              value={strings(attachments.origins)}
              onChange={(origins) => set('attachments', { ...attachments, origins })}
              max={16}
              itemValidationMessage={validateAttachmentOrigin}
            />
          </>
        ) : null}
      </Section>
      {value.schema != null ? (
        // The v1 gateway contract refuses every Custom event schema, so none is offered.
        <Section
          title="Event data validation"
          description="Event schema validation is not supported by this gateway. Remove it before saving."
        >
          <div data-validation-path={schemaPath}>
            <Button onClick={() => set('schema', undefined)}>Remove schema validation</Button>
          </div>
        </Section>
      ) : null}
    </>
  );
}
