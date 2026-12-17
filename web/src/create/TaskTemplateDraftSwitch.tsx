import { useEffect, useRef, useState, type RefObject } from 'react';
import { Button } from '../ui/Button';
import { Menu } from '../ui/Menu';
import { Modal } from '../ui/Modal';
import {
  compileTaskTemplate,
  editableTaskTemplate,
  hasTaskTemplateContent,
  templateDefinition,
  type TaskTemplateId,
} from './taskTemplateModel';
import type { useTaskDraft } from './taskDraft';
import { TaskDraftRecovery } from './TaskDraftRecovery';

export function useTaskTemplateDraftSwitch(
  draft: ReturnType<typeof useTaskDraft>,
  form: RefObject<HTMLFormElement | null>,
  input: RefObject<HTMLTextAreaElement | null>,
  clearValidation: () => void,
) {
  const [confirmation, setConfirmation] = useState<'partial' | 'replace'>();
  const [copy, setCopy] = useState<'copied' | 'failed'>();
  const [announcement, setAnnouncement] = useState('');
  const [resumeOpen, setResumeOpen] = useState(false);
  const frame = useRef<number | undefined>(undefined);
  useEffect(
    () => () => {
      if (frame.current !== undefined) cancelAnimationFrame(frame.current);
    },
    [],
  );
  const focus = (id?: TaskTemplateId) => {
    const previous = document.activeElement;
    const fromMenu = previous?.closest('[role="menu"][aria-label="Task templates"]');
    const trigger = form.current?.querySelector('.task-home__template-chip');
    setAnnouncement(
      id ? `Template changed to ${templateDefinition(id).name}.` : 'Switched to a free-text task.',
    );
    if (frame.current !== undefined) cancelAnimationFrame(frame.current);
    // The menu restores its trigger as it closes. Treat that specific focus
    // return as part of the selection, while respecting unrelated navigation.
    frame.current = requestAnimationFrame(() => {
      frame.current = undefined;
      const active = document.activeElement;
      if (active !== previous && active !== document.body && !(fromMenu && active === trigger))
        return;
      const target = id
        ? form.current?.querySelector<HTMLInputElement>('[data-template-field]')
        : input.current;
      target?.focus();
    });
  };
  const select = (id: TaskTemplateId) => {
    if (!draft.selectTemplate(id)) return;
    clearValidation();
    focus(id);
  };
  const switchToText = () => {
    if (!draft.clearTemplate()) return;
    setConfirmation(undefined);
    clearValidation();
    focus();
  };
  const clear = () => {
    setCopy(undefined);
    const compiled = draft.template && compileTaskTemplate(editableTaskTemplate(draft.template));
    const hasFields = draft.template && hasTaskTemplateContent(draft.template);
    if (compiled?.issue && hasFields) setConfirmation('partial');
    else if (!compiled?.issue && draft.text && draft.text !== compiled?.text)
      setConfirmation('replace');
    else switchToText();
  };
  const filled = draft.template
    ? templateDefinition(draft.template.id)
        .fields.map(({ key, label }) => {
          const value = (draft.template!.fields as Readonly<Record<string, string>>)[key];
          return value ? `${label}: ${value}` : '';
        })
        .filter(Boolean)
        .join('\n')
    : draft.text;
  const copyFields = (
    <>
      <Button
        onClick={() => {
          void navigator.clipboard?.writeText(filled).then(
            () => setCopy('copied'),
            () => setCopy('failed'),
          );
          if (!navigator.clipboard) setCopy('failed');
        }}
      >
        Copy filled details
      </Button>
      {copy === 'copied' ? <p role="status">Filled details copied.</p> : null}
      {copy === 'failed' ? (
        <label>
          Copy is unavailable. Select and copy your filled details.
          <textarea className="input" readOnly value={filled} />
        </label>
      ) : null}
    </>
  );
  const retained = draft.template ? [] : (draft.templates ?? []);
  const [first] = retained;
  return {
    select,
    clear,
    feedback: (
      <>
        <p className="sr-only" aria-live="polite" aria-atomic="true">
          {announcement}
        </p>
        <TaskDraftRecovery
          drafts={draft.recoverable}
          onRestore={(id) => {
            const saved = draft.recoverable.find((value) => value.id === id);
            if (!saved || !draft.restoreSavedDraft(id)) return;
            clearValidation();
            focus(saved.draft.template?.id);
          }}
        />
        {retained.length > 1 ? (
          <div className="task-home__status">
            <Menu
              label="Saved template drafts"
              open={resumeOpen}
              onClose={() => setResumeOpen(false)}
              anchor={
                <Button
                  variant="outline"
                  aria-haspopup="menu"
                  aria-expanded={resumeOpen}
                  onClick={() => setResumeOpen(!resumeOpen)}
                >
                  Resume template draft
                </Button>
              }
              items={retained.map(({ id }) => ({ id, label: templateDefinition(id).name }))}
              onSelect={(id) => {
                setResumeOpen(false);
                const saved = retained.find((template) => template.id === id);
                if (saved) select(saved.id);
              }}
            />
          </div>
        ) : first ? (
          <div className="task-home__status">
            <p>Your {first.id} template draft is kept separately.</p>
            <Button variant="outline" onClick={() => select(first.id)}>
              Resume {first.id} template
            </Button>
          </div>
        ) : null}
        {draft.error && !confirmation ? copyFields : null}
        <Modal
          open={confirmation !== undefined}
          title={
            confirmation === 'replace'
              ? 'Replace your free-text draft?'
              : 'Keep this template draft?'
          }
          description={
            confirmation === 'replace'
              ? 'Converting will replace your separate free-text draft with the complete task preview. Your template fields will be kept.'
              : 'Your template is not complete yet. Switching will open your separate free-text draft.'
          }
          onClose={() => setConfirmation(undefined)}
          footer={
            <>
              <Button variant="primary" onClick={() => setConfirmation(undefined)}>
                Keep editing template
              </Button>
              <Button variant="outline" onClick={switchToText}>
                {confirmation === 'replace' ? 'Replace free-text draft' : 'Switch and keep draft'}
              </Button>
            </>
          }
        >
          <p>Template fields, repository and computer choices stay with this task draft.</p>
          {draft.error ? (
            <>
              <p role="alert">{draft.error}</p>
              {copyFields}
            </>
          ) : null}
        </Modal>
      </>
    ),
  };
}
