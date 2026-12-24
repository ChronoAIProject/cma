import { Picker } from '../ui/Picker';
import { useState } from 'react';
import type { CreateInlineWorkspaceRequest } from '@cma/client';
import type { CmaWebClient } from '../api/client';
import type { WorkspaceDetail } from '../api/types';
import { Button } from '../ui/Button';
import { Modal } from '../ui/Modal';
import { RefusalNotice } from '../ui/RefusalNotice';
import { Presence } from '../ui/Presence';
import { useConnectionGate } from '../connections/useConnectionGate';
import { validRepository } from './repository';
import { useCreationCommand } from './transaction';
import './Create.css';

type InlineSourceType = CreateInlineWorkspaceRequest['source']['type'];
const EMPTY_SOURCE = 'empty' as const;
const GIT_SOURCE = 'git_repository' as const;
const WORKSPACE_NAME_HELP =
  'Use 1–64 characters. Start with an ASCII letter or digit. The rest can also contain periods, underscores, and hyphens.';

// Match the API's validate_workspace_name. For ASCII names, bytes equal characters.
const WORKSPACE_NAME = /^[A-Za-z0-9][A-Za-z0-9._-]{0,63}$/;

/** Direct Agent Manager workspace admission without a Workspace Profile picker. */
export function InlineWorkspaceCard({
  client,
  sandboxId,
  onCreated,
  onClose,
}: {
  readonly client: CmaWebClient;
  readonly sandboxId: string;
  readonly onCreated: (workspace: WorkspaceDetail) => void;
  readonly onClose: () => void;
}) {
  const [sourceType, setSourceType] = useState<InlineSourceType>(EMPTY_SOURCE);
  const [name, setName] = useState('workspace');
  const [nameTouched, setNameTouched] = useState(false);
  const [url, setUrl] = useState('');
  const [repositoryTouched, setRepositoryTouched] = useState(false);
  const [reference, setReference] = useState('');
  const [submittedName, setSubmittedName] = useState<string>();
  const command = useCreationCommand(onCreated);
  const connections = useConnectionGate();
  const repositoryUrl = url.trim();
  // The Workspace API checks the raw authority before URL normalization.
  const repositoryReady =
    repositoryUrl.startsWith('https://github.com/') && validRepository(repositoryUrl);
  const repositoryError = repositoryTouched && !repositoryReady;
  const workspaceName = name.trim();
  const clone = sourceType === GIT_SOURCE;
  const derivedName =
    clone && repositoryReady && workspaceName === ''
      ? new URL(repositoryUrl).pathname
          .replace(/\/$/, '')
          .split('/')
          .at(-1)!
          .replace(/\.git$/, '')
      : undefined;
  const effectiveName = derivedName ?? workspaceName;
  const nameReady = WORKSPACE_NAME.test(effectiveName);
  const waitingForRepositoryName = clone && workspaceName === '' && !repositoryReady;
  const nameError =
    !waitingForRepositoryName && !nameReady && (nameTouched || derivedName !== undefined);
  const ready = nameReady && (!clone || repositoryReady);
  const failure = command.failure;
  const duplicateName = !failure?.uncertain && failure?.code === 'workspace_name_conflict';
  const nameConflict = duplicateName && submittedName === effectiveName;
  const submitUnavailable = command.pending || command.waiting || (!failure?.uncertain && !ready);

  const submit = () => {
    if (!ready) return;
    const source =
      sourceType === EMPTY_SOURCE
        ? ({ type: 'empty' } as const)
        : {
            type: GIT_SOURCE,
            url: repositoryUrl,
            ...(reference.trim() === '' ? {} : { reference: reference.trim() }),
          };
    setSubmittedName(effectiveName);
    connections.run({ type: 'sandbox', id: sandboxId }, () => {
      void command.submit((options) =>
        client.createInlineWorkspace(
          sandboxId,
          {
            source,
            ...(workspaceName === '' ? {} : { name: workspaceName }),
          },
          options,
        ),
      );
    });
  };

  if (connections.pending) return connections.dialog;
  return (
    <Modal
      open
      title="New workspace"
      onClose={onClose}
      dismissible={!command.locked}
      footer={
        <>
          <Button aria-disabled={command.locked} onClick={() => !command.locked && onClose()}>
            Cancel
          </Button>
          <Button
            variant="primary"
            data-initial-focus={submittedName === undefined ? undefined : 'true'}
            aria-disabled={submitUnavailable}
            onClick={() => {
              if (submitUnavailable) return;
              if (failure?.uncertain) command.retry();
              else submit();
            }}
          >
            {command.pending
              ? 'Creating'
              : command.failure?.uncertain
                ? 'Retry creation'
                : 'Create workspace'}
          </Button>
        </>
      }
    >
      <div className="create-form">
        <div className="create-form__field">
          <label htmlFor="inline-workspace-source">Workspace source</label>
          <p className="profile-field__help">
            Agent Manager sends this source directly to agent-sandbox. No Workspace Profile is
            required.
          </p>
          <Picker
            id="inline-workspace-source"
            value={sourceType}
            disabled={command.locked}
            onChange={(choice) => setSourceType(choice as InlineSourceType)}
            label="Workspace source"
            options={[
              { value: EMPTY_SOURCE, label: 'Empty workspace' },
              { value: GIT_SOURCE, label: 'Clone a GitHub repository' },
            ]}
          />
        </div>
        <div className="create-form__field">
          <label htmlFor="inline-workspace-name">Workspace name</label>
          <input
            id="inline-workspace-name"
            value={name}
            disabled={command.locked}
            onChange={(event) => setName(event.target.value)}
            onBlur={() => setNameTouched(true)}
            aria-invalid={nameError || nameConflict || undefined}
            aria-describedby={
              nameConflict
                ? 'inline-workspace-name-help inline-workspace-name-conflict'
                : 'inline-workspace-name-help'
            }
            placeholder="workspace"
          />
          <p
            id="inline-workspace-name-help"
            className={nameError ? 'field__error' : 'field__hint'}
            role={nameError ? 'alert' : undefined}
          >
            {nameError && derivedName !== undefined
              ? 'Enter a Workspace name for this repository. '
              : ''}
            {WORKSPACE_NAME_HELP}
            {clone && !nameError ? ' Leave blank to use the repository name.' : ''}
          </p>
          {nameConflict ? (
            <p id="inline-workspace-name-conflict" className="field__error" role="alert">
              {failure.message}
            </p>
          ) : null}
        </div>
        {sourceType === GIT_SOURCE ? (
          <>
            <div className="create-form__field">
              <label htmlFor="inline-workspace-url">GitHub repository URL</label>
              <input
                id="inline-workspace-url"
                type="url"
                value={url}
                disabled={command.locked}
                onChange={(event) => setUrl(event.target.value)}
                onBlur={() => setRepositoryTouched(true)}
                aria-invalid={repositoryError || undefined}
                aria-describedby={repositoryError ? 'inline-workspace-url-error' : undefined}
                placeholder="https://github.com/org/repository"
                required
              />
              {repositoryError ? (
                <p id="inline-workspace-url-error" className="field__error" role="alert">
                  Enter an HTTPS GitHub repository URL.
                </p>
              ) : null}
            </div>
            <div className="create-form__field">
              <label htmlFor="inline-workspace-reference">Branch or ref (optional)</label>
              <input
                id="inline-workspace-reference"
                value={reference}
                disabled={command.locked}
                onChange={(event) => setReference(event.target.value)}
                placeholder="main"
              />
            </div>
          </>
        ) : null}
        <Presence>
          {failure === undefined || duplicateName ? null : (
            <RefusalNotice
              className="create-error"
              message={failure.message}
              retryAt={failure.retryAt}
            />
          )}
        </Presence>
      </div>
    </Modal>
  );
}
