import type { cmaeg } from '@cma/client';
import { Input } from '../ui/Input';
import { revisionFields } from './channelProfileRevision';

type Field = keyof typeof revisionFields;
export type RevisionDraft = {
  base: cmaeg.EventWorkerProfile;
  version: number;
  profile: cmaeg.EventWorkerProfile;
  skills: string;
  scope: string;
  fields: readonly string[];
};

export function revisionDraft(
  profile: cmaeg.EventWorkerProfile,
  version: number,
  fields: readonly string[] = [],
): RevisionDraft {
  return {
    base: profile,
    version,
    fields,
    profile,
    skills: (profile.context.skills ?? [])
      .map(({ id, version }) => (version == null ? id : `${id}@${version}`))
      .join('\n'),
    scope: (profile.permission.service_scope ?? []).join('\n'),
  };
}

export function projectRevision(draft: RevisionDraft, fields: readonly string[]) {
  const { base, profile } = draft;
  const lines = (value: string) => value.split('\n').filter((line) => line !== '');
  return {
    ...base,
    model: fields.includes(revisionFields.model) ? profile.model : base.model,
    context: {
      ...base.context,
      ...(fields.includes(revisionFields.prompt) &&
        base.context.system_prompt !== profile.context.system_prompt && {
          system_prompt: profile.context.system_prompt,
        }),
      ...(fields.includes(revisionFields.skills) &&
        draft.skills !== revisionDraft(base, draft.version).skills && {
          skills: lines(draft.skills).map((line) => {
            const separator = line.indexOf('@');
            return separator === -1
              ? { source: 'ornn' as const, id: line }
              : {
                  source: 'ornn' as const,
                  id: line.slice(0, separator),
                  version: line.slice(separator + 1),
                };
          }),
        }),
    },
    permission: {
      ...base.permission,
      ...(fields.includes(revisionFields.scope) &&
        draft.scope !== revisionDraft(base, draft.version).scope && {
          service_scope: lines(draft.scope),
        }),
    },
  };
}

export function ProfileRevisionFields({
  draft,
  fields,
  locked,
  onChange,
}: {
  draft: RevisionDraft;
  fields: readonly string[];
  locked: boolean;
  onChange: (draft: RevisionDraft) => void;
}) {
  const { profile } = draft;
  const readOnly = (field: Field) => locked || !fields.includes(revisionFields[field]);
  return (
    <>
      <div className="profile-revision-grid">
        <label>
          Model
          <Input
            value={profile.model.model}
            readOnly={readOnly('model')}
            onChange={(event) =>
              onChange({
                ...draft,
                profile: { ...profile, model: { ...profile.model, model: event.target.value } },
              })
            }
          />
        </label>
        <label>
          Thinking effort
          <select
            value={profile.model.thinking_effort}
            aria-disabled={readOnly('model')}
            onChange={(event) => {
              if (readOnly('model')) return;
              const thinking_effort = event.target.value;
              if (
                thinking_effort === 'minimal' ||
                thinking_effort === 'low' ||
                thinking_effort === 'medium' ||
                thinking_effort === 'high' ||
                thinking_effort === 'very_high'
              ) {
                onChange({
                  ...draft,
                  profile: { ...profile, model: { ...profile.model, thinking_effort } },
                });
              }
            }}
          >
            {['minimal', 'low', 'medium', 'high', 'very_high'].map((effort) => (
              <option key={effort}>{effort}</option>
            ))}
          </select>
        </label>
      </div>
      <label>
        System prompt
        <textarea
          value={profile.context.system_prompt ?? ''}
          readOnly={readOnly('prompt')}
          onChange={(event) =>
            onChange({
              ...draft,
              profile: {
                ...profile,
                context: { ...profile.context, system_prompt: event.target.value },
              },
            })
          }
        />
      </label>
      <label>
        Skills (one ID or ID@version per line)
        <textarea
          value={draft.skills}
          readOnly={readOnly('skills')}
          onChange={(event) => onChange({ ...draft, skills: event.target.value })}
        />
      </label>
      <label>
        Service scope (one service per line)
        <textarea
          value={draft.scope}
          readOnly={readOnly('scope')}
          onChange={(event) => onChange({ ...draft, scope: event.target.value })}
        />
      </label>
    </>
  );
}

export function RevisionChanges({
  before,
  after,
}: {
  before: cmaeg.EventWorkerProfile;
  after: cmaeg.EventWorkerProfile;
}) {
  const rows = [
    ['Prompt', before.context.system_prompt ?? '', after.context.system_prompt ?? ''],
    ['Skills', revisionDraft(before, 0).skills, revisionDraft(after, 0).skills],
    [
      'Model',
      `${before.model.model} · ${before.model.thinking_effort}`,
      `${after.model.model} · ${after.model.thinking_effort}`,
    ],
    [
      'Service scope',
      (before.permission.service_scope ?? []).join('\n'),
      (after.permission.service_scope ?? []).join('\n'),
    ],
  ].filter(([, original, proposed]) => original !== proposed);
  return rows.length ? (
    <section>
      <h3>Review the changes</h3>
      {rows.map(([field, original, proposed]) => (
        <div key={field} className="profile-revision-change">
          <h4>{field}</h4>
          <dl className="profile-revision-facts">
            <div>
              <dt>Saved</dt>
              <dd>{original || 'Empty'}</dd>
            </div>
            <div>
              <dt>Proposed</dt>
              <dd>{proposed || 'Empty'}</dd>
            </div>
          </dl>
        </div>
      ))}
    </section>
  ) : (
    <p>Change the default configuration to prepare a publication.</p>
  );
}
