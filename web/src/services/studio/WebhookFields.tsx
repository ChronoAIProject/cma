import { attachmentPathError, validateAttachmentOrigin } from './contracts/fields';
import { AdvancedFields } from './StudioFields';
import { AsyncStatus } from '../../ui/AsyncStatus';
import { Button } from '../../ui/Button';
import { Choice, Section, StringList, TextField, Toggle } from './FieldControls';
import { object, strings, text, type Fields } from '../channelForm/model';
import { useValidationPath } from './FieldIssues';
import { useHmacReferenceError } from './CredentialFields';

export function CustomSourceFields({
  value,
  onChange,
  attachmentDescription,
}: EditorFields & { attachmentDescription?: string }) {
  const field = bind({ value, onChange });
  const auth = object(value.auth);
  const attachments = field('/attachments', 'Accept event attachments');
  const hashes = field('/auth/key_hashes', 'Allowed key hashes');
  const pointer = field('/attachments/pointer', 'Attachment list path');
  const origins = field('/attachments/origins', 'Allowed HTTPS origins');
  const schemaPath = useValidationPath('schema');
  const hmacError = useHmacReferenceError('auth/key_id');
  return (
    <Section title="Signature and payload">
      <Choice
        {...field('/auth/type', 'Authentication method')}
        options={[
          { value: 'hmac', label: 'HMAC signature' },
          { value: 'nyxid_key', label: 'NyxID agent key' },
        ]}
        onChange={(type) =>
          field('/auth', '').onChange(
            type === 'hmac' ? { type, key_id: '' } : { type, key_hashes: [] },
          )
        }
      />
      {auth.type === 'hmac' ? (
        <TextField
          {...field('/auth/key_id', 'HMAC key ID')}
          validationMessage={hmacError}
          required
        />
      ) : (
        <StringList {...hashes} value={strings(hashes.value)} />
      )}
      <AdvancedFields title="Payload options">
        <TextField {...field('/prompt_template', 'Prompt template')} multiline />
        <Toggle
          {...attachments}
          value={attachments.value != null}
          onChange={(enabled) =>
            attachments.onChange(enabled ? { pointer: '/attachments', origins: [] } : undefined)
          }
          hint={attachmentDescription ?? 'Allow attachments from approved HTTPS origins.'}
        />
        {attachments.value != null && (
          <>
            <TextField
              {...pointer}
              validationMessage={attachmentPathError(text(pointer.value))}
              hint="Path inside event data, for example /attachments."
              required
            />
            <StringList
              {...origins}
              value={strings(origins.value)}
              max={16}
              itemValidationMessage={validateAttachmentOrigin}
            />
          </>
        )}
      </AdvancedFields>
      {value.schema != null && (
        <div data-validation-path={schemaPath}>
          <p>Event schema validation is not supported by this gateway. Remove it before saving.</p>
          <Button
            variant="danger"
            size="sm"
            onClick={() => field('/schema', '').onChange(undefined)}
          >
            Remove schema validation
          </Button>
        </div>
      )}
    </Section>
  );
}

import { useCallback, useState } from 'react';
import type { cmaeg } from '@cma/client';
import type { Denied } from '../client';
import { readGitHubApps, readGitHubBinding } from '../../data/services/channels/studio';
import { bind, type EditorFields } from './StudioFields';
import { DiscoveryStatus, useStudioRead } from './StudioDiscovery';

export function useGitHubFacts(active: boolean, value: Fields, denied: Denied) {
  const [pages, setPages] = useState<cmaeg.AppIntegration[]>([]);
  const [cursor, setCursor] = useState<string>();
  const [bindingRef, setBindingRef] = useState('');
  const load = useCallback((signal: AbortSignal) => readGitHubApps(signal, cursor), [cursor]);
  // A GitHub permission refusal applies to that integration read. Session expiry still withdraws the gateway.
  const authDenied: Denied = (code) => {
    if (code === 401) denied(code);
  };
  const apps = useStudioRead(active, load, authDenied);
  const page = apps.read.status === 'ready' ? apps.read.value : undefined;
  const options = [...pages, ...(page?.items ?? [])].filter(
    (app) => app.status === 'verified' && app.webhook_credential.present,
  );
  const selected = options.find(({ app_ref }) => app_ref === value.app_ref);
  const binding = useStudioRead(
    active && !!selected && !!bindingRef.trim(),
    useCallback(
      (signal: AbortSignal) =>
        selected
          ? readGitHubBinding(bindingRef.trim(), selected, signal)
          : Promise.reject(new Error('Choose a verified App.')),
      [bindingRef, selected],
    ),
    authDenied,
  );
  const installation = binding.read.status === 'ready' ? binding.read.value : undefined;
  return {
    apps,
    options,
    selected,
    binding,
    bindingRef,
    setBindingRef,
    installation,
    more: page?.next_cursor
      ? () => {
          setPages([...pages, ...page.items]);
          setCursor(page.next_cursor ?? undefined);
        }
      : undefined,
    capabilities: options.map((app) => ({
      ...app,
      webhookCredentialPresent: app.webhook_credential.present,
      installations: selected === app && installation ? [installation] : [],
    })),
  };
}

export function githubScope(value: Fields) {
  const ids = (field: string) =>
    Array.isArray(value[field]) ? value[field].filter(Number.isSafeInteger).join(', ') : '';
  return {
    installations: ids('installation_ids'),
    repositories: ids('repository_ids'),
    excludedRepositories: ids('deny_repository_ids'),
  };
}

export function GitHubFields({
  value,
  onChange,
  github,
}: EditorFields & { github: ReturnType<typeof useGitHubFacts> }) {
  const [copyStatus, setCopyStatus] = useState('');
  const field = bind({ value, onChange });
  const authorized = github.installation;
  const selectedScope = githubScope(value);
  const selectedIds = Array.isArray(value.repository_ids) ? value.repository_ids : [];
  const selection = field('/repository_ids', 'Repositories');
  return (
    <Section title="GitHub App">
      {github.options.length > 0 && (
        <Choice
          {...field('/app_ref', 'Select a verified GitHub App')}
          options={github.options.map((app) => ({
            value: app.app_ref,
            label: `${app.display_name} · ${app.host}`,
          }))}
          onChange={(app_ref) =>
            onChange({
              ...value,
              app_ref,
              installation_ids: [],
              repository_ids: [],
              deny_repository_ids: [],
            })
          }
        />
      )}
      {github.apps.read.status === 'ready' && !github.options.length && !github.more && (
        <p>No eligible GitHub Apps. Verify an App with a webhook credential to continue.</p>
      )}
      <DiscoveryStatus
        status={github.apps.read.status}
        resource="sources"
        retry={github.apps.retry}
      />
      {github.more && (
        <Button variant="outline" size="sm" onClick={github.more}>
          Load more Apps
        </Button>
      )}
      {(selectedScope.installations ||
        selectedScope.repositories ||
        selectedScope.excludedRepositories) && (
        <dl className="studio-review-details" aria-label="Selected GitHub scope">
          <div>
            <dt>Installations</dt>
            <dd>{selectedScope.installations || 'None'}</dd>
          </div>
          <div>
            <dt>Repositories</dt>
            <dd>{selectedScope.repositories || 'None selected'}</dd>
          </div>
          {selectedScope.excludedRepositories && (
            <div>
              <dt>Excluded repositories</dt>
              <dd>{selectedScope.excludedRepositories}</dd>
            </div>
          )}
        </dl>
      )}
      {github.selected && (
        <>
          <TextField
            label="Installation binding reference"
            value={github.bindingRef}
            onChange={github.setBindingRef}
          />
          <DiscoveryStatus
            status={github.binding.read.status}
            resource="installation binding"
            retry={github.binding.retry}
          />
          {authorized?.repositories.length === 0 && (
            <p className="channel-field-hint">No authorized repositories in this binding.</p>
          )}
          {authorized ? (
            <>
              <Toggle
                {...field('/installation_ids', 'Installation ' + authorized.id)}
                value={
                  Array.isArray(value.installation_ids) &&
                  value.installation_ids.includes(authorized.id)
                }
                onChange={(enabled) =>
                  onChange({
                    ...value,
                    installation_ids: enabled ? [authorized.id] : [],
                    repository_ids: [],
                  })
                }
              />
              {authorized.repositories.map((id) => (
                <Toggle
                  key={id}
                  label={`Repository ${id}`}
                  value={selectedIds.includes(id)}
                  onChange={(enabled) =>
                    selection.onChange(
                      enabled ? [...selectedIds, id] : selectedIds.filter((item) => item !== id),
                    )
                  }
                />
              ))}
            </>
          ) : (
            github.binding.read.status === 'idle' && (
              <p className="channel-field-hint">
                Enter a binding reference to check current authorization.
              </p>
            )
          )}
          {/^https:\/\//.test(github.selected.webhook_url) && (
            <>
              <TextField label="Webhook URL" value={github.selected.webhook_url} readOnly />
              <Button
                variant="outline"
                size="sm"
                onClick={() =>
                  void navigator.clipboard.writeText(github.selected!.webhook_url).then(
                    () => setCopyStatus('URL copied.'),
                    () => setCopyStatus('Could not copy URL.'),
                  )
                }
              >
                Copy URL
              </Button>
              {copyStatus && (
                <AsyncStatus as="p" live="polite">
                  {copyStatus}
                </AsyncStatus>
              )}
              <p>
                Use this URL in your GitHub App webhook settings. GitHub signs requests with
                X-Hub-Signature-256.
              </p>
            </>
          )}
        </>
      )}
      {(['events', 'actions'] as const).map((key) => (
        <StringList
          key={key}
          {...field(`/${key}`, key === 'events' ? 'Events' : 'Actions')}
          value={strings(value[key])}
          max={key === 'events' ? 32 : 64}
          requiredItems
        />
      ))}
      <AdvancedFields title="Prompt template and repository exclusions">
        <TextField {...field('/prompt_template', 'Prompt template')} multiline />
        <StringList
          {...field('/deny_repository_ids', 'Excluded repository ID')}
          value={
            Array.isArray(value.deny_repository_ids) ? value.deny_repository_ids.map(String) : []
          }
          onChange={(ids) => field('/deny_repository_ids', '').onChange(ids.map(Number))}
        />
      </AdvancedFields>
    </Section>
  );
}
