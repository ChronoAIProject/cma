import { AsyncStatus } from '../ui/AsyncStatus';
import { Picker } from '../ui/Picker';
import type { SetStateAction } from 'react';
import type { TriggerContent, TriggerInlineTarget } from '@cma/client';
import { Input } from '../ui/Input';
import { FormField } from '../ui/forms/FormField';
import { fieldState } from '../ui/forms/fieldBinding';
import { inlineResultSentence } from './model';
import { EFFORT_STOPS } from '../agent/settingsChoices';
import { PERMISSION_CHOICES } from '../agent/permissionModes';
import { unknownEffortLabel, unknownPermissionLabel } from '../vocabulary/agentSettings';

export function InlineTargetStep({
  value,
  errors,
  disabled,
  onChange,
}: {
  readonly value: TriggerContent;
  readonly errors: Readonly<Record<string, string>>;
  readonly disabled: boolean;
  readonly onChange: (value: SetStateAction<TriggerContent>) => void;
}) {
  const target = value.target.inline as TriggerInlineTarget;
  const desktop = target.machine_included === true;
  const model = target.agent.model ?? '';
  const modelError = errors['target.inline.agent.model'];
  const updateTarget = (next: SetStateAction<TriggerInlineTarget>) =>
    onChange((current) => ({
      ...current,
      target: {
        ...current.target,
        inline: typeof next === 'function' ? next(current.target.inline!) : next,
      },
    }));
  const updateAgent = (patch: Partial<TriggerInlineTarget['agent']>) =>
    updateTarget((current) => ({ ...current, agent: { ...current.agent, ...patch } }));
  const workspace = target.workspace ?? {};
  const repository = workspace.repository;
  const repositoryUrl = repository?.url ?? '';
  const setRepository = (next: { url: string; ref?: string } | undefined) =>
    updateTarget((current) => ({
      ...current,
      workspace: next === undefined ? undefined : { repository: next },
    }));
  return (
    <>
      {errors['target.inline.image'] === undefined ? null : (
        <p className="trigger-error" role="alert">
          {errors['target.inline.image']}
        </p>
      )}
      <div className="trigger-field">
        <FormField
          layout="checkbox"
          className="trigger-checkbox"
          label="Include a shared desktop"
          revision={Number(desktop)}
          state={fieldState(Number(desktop))}
          describedBy="trigger-desktop-description"
          groupErrorId={
            errors['target.inline.machine_included'] ? 'trigger-command-error' : undefined
          }
        >
          {(binding) => (
            <input
              {...binding}
              type="checkbox"
              checked={desktop}
              disabled={disabled || target.image !== undefined}
              onChange={(event) => {
                const checked = event.currentTarget.checked;
                updateTarget((current) => {
                  const next = { ...current };
                  if (checked) next.machine_included = true;
                  else delete next.machine_included;
                  return next;
                });
              }}
            />
          )}
        </FormField>
        <p id="trigger-desktop-description" className="trigger-caption">
          {target.image
            ? 'This Trigger uses a fixed image. A shared desktop requires a managed environment.'
            : 'Each visitor and their Agent can use the same Linux desktop and Chromium browser.'}
        </p>
      </div>
      <FormField
        id="trigger-inline-model"
        label="Model"
        className="trigger-field"
        hint={modelError === undefined ? 'Leave blank to use the deployment default.' : undefined}
        hintClassName="trigger-caption"
        errorClassName="trigger-error"
        announceError
        revision={model}
        state={fieldState(model, modelError)}
      >
        {(binding) => (
          <Input
            {...binding}
            value={model}
            disabled={disabled}
            placeholder="Deployment default"
            onChange={(event) => updateAgent({ model: event.target.value || undefined })}
          />
        )}
      </FormField>
      <div className="trigger-field">
        <label htmlFor="trigger-inline-reasoning">Reasoning effort</label>
        <Picker
          id="trigger-inline-reasoning"
          value={target.agent.reasoning_effort}
          disabled={disabled}
          onChange={(reasoning_effort) => updateAgent({ reasoning_effort })}
          label="Reasoning effort"
          options={EFFORT_STOPS}
          unknownValueLabel={unknownEffortLabel}
        />
      </div>
      <div className="trigger-field">
        <label htmlFor="trigger-inline-permission">Permission level</label>
        <Picker
          id="trigger-inline-permission"
          value={target.agent.permission_mode}
          disabled={disabled}
          onChange={(permission_mode) => updateAgent({ permission_mode })}
          label="Permission level"
          options={PERMISSION_CHOICES}
          unknownValueLabel={unknownPermissionLabel}
        />
      </div>
      <div className="trigger-field">
        <label htmlFor="trigger-inline-skills">Skills (comma separated)</label>
        <Input
          id="trigger-inline-skills"
          value={target.agent.skills.map((skill) => skill.id).join(', ')}
          disabled={disabled}
          onChange={(event) =>
            updateAgent({
              skills: event.target.value
                .split(',')
                .map((id) => id.trim())
                .filter(Boolean)
                .map((id) => ({ source: 'ornn' as const, id })),
            })
          }
        />
      </div>
      <div className="trigger-field">
        <label htmlFor="trigger-inline-services">Agent key scope services (comma separated)</label>
        <Input
          id="trigger-inline-services"
          value={target.agent.services.join(', ')}
          disabled={disabled}
          onChange={(event) =>
            updateAgent({
              services: event.target.value
                .split(',')
                .map((service) => service.trim())
                .filter(Boolean),
            })
          }
        />
      </div>
      <div className="trigger-field">
        <label htmlFor="trigger-inline-system-prompt">System prompt</label>
        <textarea
          id="trigger-inline-system-prompt"
          rows={4}
          value={target.agent.system_prompt}
          disabled={disabled}
          onChange={(event) => updateAgent({ system_prompt: event.target.value })}
        />
      </div>
      <FormField
        id="trigger-inline-repository"
        label="GitHub repository (optional)"
        className="trigger-field"
        errorClassName="trigger-error"
        announceError
        revision={repositoryUrl}
        state={fieldState(repositoryUrl, errors['target.inline.workspace.repository'])}
      >
        {(binding) => (
          <>
            <Input
              {...binding}
              value={repositoryUrl}
              disabled={disabled}
              placeholder="https://github.com/org/repository"
              onChange={(event) => {
                const url = event.target.value;
                setRepository(url === '' ? undefined : { url, ref: repository?.ref });
              }}
            />
            <Input
              aria-label="GitHub repository ref"
              value={repository?.ref ?? ''}
              disabled={disabled || repository === undefined}
              placeholder="main (optional)"
              onChange={(event) =>
                setRepository(
                  repository === undefined
                    ? undefined
                    : { url: repository.url, ref: event.target.value || undefined },
                )
              }
            />
          </>
        )}
      </FormField>
      <AsyncStatus as="p" live="polite" className="trigger-result">
        {inlineResultSentence(target)}
      </AsyncStatus>
    </>
  );
}
