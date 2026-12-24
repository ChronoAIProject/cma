import { Picker } from '../ui/Picker';
import { useLayoutEffect, useRef, useState } from 'react';
import type { CreateInlineWorkspaceInput } from '../api/types';
import { Button } from '../ui/Button';
import { CommandFeedback } from '../ui/CommandFeedback';
import { focusLostToDocument } from '../ui/focus';
import { Modal } from '../ui/Modal';
import { recoverFocus } from '../ui/plate';
import { useConnectionGate } from '../connections/useConnectionGate';
import { useCommand } from '../data/command/useCommand';
import { createWorkspace, newWorkspaceName, repositoryName } from '../data/workspaces/create';
import { validRepository } from './repository';
import './Create.css';

type InlineSourceType = CreateInlineWorkspaceInput['source']['type'];
const EMPTY_SOURCE = 'empty' as const;
const GIT_SOURCE = 'git_repository' as const;
const WORKSPACE_NAME_HELP =
  'Use 1–64 characters. Start with an ASCII letter or digit. The rest can also contain periods, underscores, and hyphens.';

// Match the API's validate_workspace_name. For ASCII names, bytes equal characters.
const WORKSPACE_NAME = /^[A-Za-z0-9][A-Za-z0-9._-]{0,63}$/;

/** Direct Agent Manager workspace admission without a Workspace Profile picker. */
export function InlineWorkspaceCard({
  sandboxId,
  onCreated,
  onClose,
}: {
  readonly sandboxId: string;
  readonly onCreated: () => void;
  readonly onClose: () => void;
}) {
  const create = useCommand(createWorkspace, sandboxId, onCreated);
  const locked = create.state === 'sending' || create.state === 'uncertain';
  // A dialog that opens on an open question, or on a refusal that waited, shows what was sent.
  const [sent] = useState(locked || create.state === 'refused' ? create.input : undefined);
  const [sourceType, setSourceType] = useState<InlineSourceType>(sent?.source.type ?? EMPTY_SOURCE);
  const [name, setName] = useState(sent ? (sent.name ?? '') : 'workspace');
  const [nameTouched, setNameTouched] = useState(false);
  const sentRepository = sent?.source.type === GIT_SOURCE ? sent.source : undefined;
  const [url, setUrl] = useState(sentRepository?.url ?? '');
  const [repositoryTouched, setRepositoryTouched] = useState(false);
  const [reference, setReference] = useState(sentRepository?.reference ?? '');
  const connections = useConnectionGate();
  const repositoryUrl = url.trim();
  // The Workspace API checks the raw authority before URL normalization.
  const repositoryReady =
    repositoryUrl.startsWith('https://github.com/') && validRepository(repositoryUrl);
  const repositoryError = repositoryTouched && !repositoryReady;
  const workspaceName = name.trim();
  const clone = sourceType === GIT_SOURCE;
  const derivedName =
    clone && repositoryReady && workspaceName === '' ? repositoryName(repositoryUrl) : undefined;
  const effectiveName = derivedName ?? workspaceName;
  const nameReady = WORKSPACE_NAME.test(effectiveName);
  const waitingForRepositoryName = clone && workspaceName === '' && !repositoryReady;
  const nameError =
    !waitingForRepositoryName && !nameReady && (nameTouched || derivedName !== undefined);
  const ready = nameReady && (!clone || repositoryReady);
  const taken =
    create.state === 'refused' && create.code === 'workspace_name_conflict' ? create : undefined;
  const nameConflict = taken !== undefined && newWorkspaceName(taken.input) === effectiveName;
  const canSubmit = create.run !== undefined && ready;

  // The field has its own message, so it takes the focus of the button that led to it.
  const nameField = useRef<HTMLInputElement>(null);
  useLayoutEffect(() => {
    if (nameConflict && focusLostToDocument()) recoverFocus(nameField.current);
  }, [nameConflict]);

  const submit = () => {
    if (!canSubmit) return;
    const source: CreateInlineWorkspaceInput['source'] =
      sourceType === EMPTY_SOURCE
        ? { type: EMPTY_SOURCE }
        : {
            type: GIT_SOURCE,
            url: repositoryUrl,
            ...(reference.trim() === '' ? {} : { reference: reference.trim() }),
          };
    connections.run({ type: 'sandbox', id: sandboxId }, () =>
      create.run?.({ source, ...(workspaceName === '' ? {} : { name: workspaceName }) }),
    );
  };

  if (connections.pending) return connections.dialog;
  return (
    <Modal
      open
      title="New workspace"
      onClose={onClose}
      dismissible={create.state !== 'sending'}
      footer={
        <>
          <Button
            aria-disabled={create.state === 'sending'}
            onClick={() => create.state !== 'sending' && onClose()}
          >
            {create.state === 'uncertain' ? 'Close' : 'Cancel'}
          </Button>
          <Button
            variant="primary"
            // The dialog returns here from a connection check, which sends the command.
            data-initial-focus={create.state === 'sending' ? 'true' : undefined}
            aria-disabled={!canSubmit}
            onClick={submit}
          >
            {create.state === 'sending' ? 'Creating' : 'Create workspace'}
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
            disabled={locked}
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
            ref={nameField}
            id="inline-workspace-name"
            value={name}
            disabled={locked}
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
              {taken.message}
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
                disabled={locked}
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
                disabled={locked}
                onChange={(event) => setReference(event.target.value)}
                placeholder="main"
              />
            </div>
          </>
        ) : null}
        {taken ? null : <CommandFeedback command={create} />}
      </div>
    </Modal>
  );
}
