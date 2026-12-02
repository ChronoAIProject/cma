import { AsyncStatus } from '../ui/AsyncStatus';
import { focusElement } from '../ui/focus/focusElement';
import { useEffect, useRef } from 'react';
import { useForm, useWatch, type FieldPath, type FieldPathValue } from 'react-hook-form';
import { Form } from '../ui/Form';
import { ProfileDraftNavigation } from './ProfileDraftNavigation';
import { Button } from '../ui/Button';
import { Input } from '../ui/Input';
import { Picker } from '../ui/Picker';
import { PERMISSION_CHOICES } from '../agent/permissionModes';
import { EFFORT_STOPS } from '../agent/settingsChoices';
import type {
  AgentProfileContent,
  ProfileDocument,
  ProfileDraft,
  ProfileEditorClient,
  SkillCatalogClient,
} from './client';
import { useProfileEditor } from './editor';
import { validateAgentProfile } from './validation';
import { Field, fieldDescription } from './Field';
import { ChoiceGroup } from './ChoiceGroup';
import { EditorActions } from './EditorActions';
import { SkillPicker } from './pickers/SkillPicker';
import './Profiles.css';

const INITIAL: ProfileDraft<AgentProfileContent> = {
  name: '',
  description: '',
  content: { thinkingEffort: 'medium', permissionLevel: 'guarded', skills: [], systemPrompt: '' },
};

export interface AgentProfileEditorProps {
  readonly client: ProfileEditorClient<AgentProfileContent>;
  readonly catalog?: SkillCatalogClient;
  readonly profileId?: string;
  readonly onSaved?: (profile: ProfileDocument<AgentProfileContent>) => void;
}

export function AgentProfileEditor(props: AgentProfileEditorProps) {
  return <AgentEditor key={props.profileId ?? 'new'} {...props} />;
}

function AgentEditor({ client, catalog, profileId, onSaved }: AgentProfileEditorProps) {
  const editor = useProfileEditor(client, profileId, INITIAL, validateAgentProfile, onSaved);
  const form = useForm<ProfileDraft<AgentProfileContent>>({
    values: editor.draft,
    shouldFocusError: false,
  });
  const { control, getValues, handleSubmit, setValue } = form;
  const draft = useWatch({ control, defaultValue: editor.draft });
  const heading = useRef<HTMLHeadingElement>(null);
  const { errors, locked } = editor;
  const title = editor.profile?.name ?? 'New agent profile';
  useEffect(() => {
    document.title = `${title} · Profiles · CMA`;
    return () => {
      document.title = 'CMA';
    };
  }, [title]);
  useEffect(() => {
    if (!editor.loading) focusElement(heading.current);
  }, [editor.loading]);
  function change<Field extends FieldPath<ProfileDraft<AgentProfileContent>>>(
    field: Field,
    value: FieldPathValue<ProfileDraft<AgentProfileContent>, Field>,
  ) {
    if (locked) return;
    setValue(field, value, { shouldDirty: true });
    editor.change(structuredClone(getValues()));
  }

  const propsFor = (field: string) => ({
    id: `profile-${field}`,
    'aria-invalid': errors[field] === undefined ? undefined : (true as const),
    'aria-describedby': fieldDescription(`profile-${field}`, errors[field]),
    disabled: locked,
  });
  if (editor.loading)
    return (
      <section className="profile-editor" aria-busy="true">
        <h1>Agent profile</h1>
        <AsyncStatus kind="loading" message="Loading profile" />
      </section>
    );
  if (editor.readError !== undefined)
    return (
      <section className="profile-editor" role="alert">
        <h1 ref={heading} tabIndex={-1}>
          Profile unavailable
        </h1>
        <p>{editor.readError}</p>
        <Button onClick={editor.reload}>Try again</Button>
      </section>
    );
  return (
    <section className="profile-editor">
      <header className="profile-editor__header">
        <div>
          <p className="profile-editor__eyebrow">Agent profile</p>
          <h1 ref={heading} tabIndex={-1}>
            {title}
          </h1>
        </div>
        {editor.profile?.retiredAt === undefined ? null : <span>Retired</span>}
      </header>
      <ProfileDraftNavigation
        dirty={editor.dirty}
        description="Your Agent Profile draft has unsaved changes."
      />
      <Form
        invalidSubmit={editor.validationAttempt}
        noValidate
        onSubmit={handleSubmit(editor.save)}
      >
        <section className="profile-editor__band">
          <h2>Profile</h2>
          <Field
            id="profile-name"
            label="Name"
            help="Choose a name that identifies this agent setup."
            error={errors.name}
          >
            <Input
              {...propsFor('name')}
              value={draft.name}
              onChange={(event) => change('name', event.target.value)}
            />
          </Field>
          <Field
            id="profile-description"
            label="Description"
            help="Describe when someone should use this profile."
            error={errors.description}
          >
            <textarea
              {...propsFor('description')}
              className="profile-textarea"
              rows={3}
              value={draft.description}
              onChange={(event) => change('description', event.target.value)}
            />
          </Field>
        </section>
        <section className="profile-editor__band">
          <h2>Agent</h2>
          <Field
            id="profile-model"
            label="Model"
            help="Leave this empty to use the deployment default."
            error={errors.model}
          >
            <Input
              {...propsFor('model')}
              value={draft.content?.model ?? ''}
              placeholder="Deployment default"
              onChange={(event) => change('content.model', event.target.value || undefined)}
            />
          </Field>
          <div className="profile-field">
            <span className="profile-field__label">Thinking effort</span>
            <ChoiceGroup
              label="Thinking effort"
              value={draft.content?.thinkingEffort ?? editor.draft.content.thinkingEffort}
              options={EFFORT_STOPS}
              disabled={locked}
              describedBy={fieldDescription('profile-thinking', errors.thinkingEffort)}
              invalid={errors.thinkingEffort !== undefined}
              onChange={(thinkingEffort) => change('content.thinkingEffort', thinkingEffort)}
            />
            <p id="profile-thinking-help" className="profile-field__help">
              Higher effort gives the agent more time to reason through a task.
            </p>
            {errors.thinkingEffort === undefined ? null : (
              <p id="profile-thinking-error" className="profile-field__error">
                {errors.thinkingEffort}
              </p>
            )}
          </div>
          <div className="profile-field">
            <span className="profile-field__label">How freely it acts</span>
            <ChoiceGroup
              label="How freely it acts"
              value={draft.content?.permissionLevel ?? editor.draft.content.permissionLevel}
              options={PERMISSION_CHOICES}
              disabled={locked}
              describedBy={fieldDescription('profile-permission', errors.permissionLevel)}
              invalid={errors.permissionLevel !== undefined}
              onChange={(permissionLevel) => change('content.permissionLevel', permissionLevel)}
            />
            <p id="profile-permission-help" className="profile-field__help">
              {PERMISSION_CHOICES.map(({ value, label, description }, index) => (
                <span key={value}>
                  {index > 0 ? ' ' : null}
                  {label} — {description}
                </span>
              ))}
            </p>
            {errors.permissionLevel === undefined ? null : (
              <p id="profile-permission-error" className="profile-field__error">
                {errors.permissionLevel}
              </p>
            )}
          </div>
        </section>
        <section className="profile-editor__band">
          <h2>Skills</h2>
          <SkillPicker
            catalog={catalog}
            value={editor.draft.content.skills}
            disabled={locked}
            error={errors.skills}
            onChange={(skills) => change('content.skills', skills)}
          />
          {errors.skills === undefined ? null : (
            <p id="profile-skills-error" className="profile-field__error">
              {errors.skills}
            </p>
          )}
        </section>
        <section className="profile-editor__band">
          <h2>Instructions</h2>
          <Field
            id="profile-systemPrompt"
            label="System prompt"
            help="These plain-text instructions apply alongside repository instructions such as AGENTS.md, not in place of them."
            error={errors.systemPrompt}
          >
            <textarea
              {...propsFor('systemPrompt')}
              className="profile-textarea"
              rows={8}
              value={draft.content?.systemPrompt ?? ''}
              onChange={(event) => change('content.systemPrompt', event.target.value)}
            />
          </Field>
        </section>
        <section className="profile-editor__band">
          <h2>Sharing</h2>
          <Field
            id="profile-visibility"
            label="Visibility"
            help="Public profiles must have a published revision; that version can be used and forked by other people."
          >
            <Picker
              id="profile-visibility"
              label="Visibility"
              value={editor.profile?.visibility ?? 'private'}
              options={[
                { value: 'private', label: 'Private' },
                {
                  value: 'public',
                  label: 'Public',
                  unavailable:
                    editor.profile?.latestRevision === undefined
                      ? 'Publish a revision first.'
                      : undefined,
                },
              ]}
              disabled={
                locked || editor.dirty || editor.profile === undefined || editor.failure?.conflict
              }
              onChange={editor.visibility}
            />
          </Field>
        </section>
        <EditorActions
          profile={editor.profile}
          dirty={editor.dirty}
          locked={locked}
          pending={editor.pending}
          readingCurrent={editor.readingCurrent}
          failure={editor.failure}
          success={editor.success}
          errorCount={Object.keys(errors).length}
          onPublish={editor.publish}
          onRetire={editor.retire}
          onRetry={editor.retry}
          onLoadCurrent={editor.loadCurrent}
        />
      </Form>
    </section>
  );
}
