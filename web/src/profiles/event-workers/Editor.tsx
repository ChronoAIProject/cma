import { useEffect, useId, useRef, useState } from 'react';
import { Controller, useForm, useWatch } from 'react-hook-form';
import { readIntent, retainIntent, clearIntent, type WorkerSaveIntent } from './intent';
import {
  ApiError,
  type EventWorkerProfileInput,
  type EventWorkerProfileRecord,
  type EventWorkerProfiles,
} from '@cma/client';
import type { CreationClient } from '../../create/client';
import { ProfilePicker } from '../../create/ProfilePicker';
import type { AppRoute } from '../../routing/routes';
import { Button } from '../../ui/Button';
import { Input } from '../../ui/Input';
import { Form } from '../../ui/Form';
import { FormField } from '../../ui/forms/FormField';
import { fieldState } from '../../ui/forms/fieldBinding';
import { useCommand } from '../../data/command';
import {
  kinds,
  policyLabels,
  workerDraft,
  workerResolver,
  type WorkerDraft,
} from './Editor.validation';
import { problem, definiteRefusal } from '../../bots/model';
import '../Profiles.css';
import '../../create/Create.css';

type Client = Pick<EventWorkerProfiles, 'get' | 'create' | 'update' | 'retire'>;
interface EditorProps {
  readonly client: Client;
  readonly profiles: CreationClient;
  readonly profileId: string;
  readonly viewerId: string;
  readonly onNavigate: (route: AppRoute) => void;
}

export function EventWorkerEditor(props: EditorProps) {
  return <WorkerEditor key={JSON.stringify([props.viewerId, props.profileId])} {...props} />;
}

function WorkerEditor({ client, profiles, profileId, viewerId, onNavigate }: EditorProps) {
  const [recovery] = useState(() => {
    try {
      return { intent: readIntent(viewerId, profileId), error: undefined };
    } catch {
      return {
        intent: undefined,
        error: 'The retained save could not be read. Restore browser storage access before saving.',
      };
    }
  });
  const [record, setRecord] = useState<EventWorkerProfileRecord>();
  const form = useForm<WorkerDraft, unknown, EventWorkerProfileInput>({
    defaultValues: workerDraft(recovery.intent?.body),
    resolver: workerResolver,
    criteriaMode: 'all',
    shouldFocusError: false,
  });
  const {
    control,
    reset,
    formState: { errors, submitCount },
  } = form;
  const name = useWatch({ control, name: 'name' });
  const fieldPrefix = useId();
  const [revisionConflict, setConflict] = useState(false);
  const [loading, setLoading] = useState(profileId !== 'new');
  const [busy, setBusy] = useState(false);
  const activeRequest = useRef(false);
  const [error, setError] = useState<string | undefined>(recovery.error);
  const [confirmRetire, setConfirmRetire] = useState(false);
  const [reload, setReload] = useState(0);
  const pending = useRef<WorkerSaveIntent | undefined>(recovery.intent);
  const [uncertain, setUncertain] = useState(recovery.intent !== undefined);
  const mounted = useRef(true);
  const command = useCommand({
    send: (intent: WorkerSaveIntent, { signal, idempotencyKey }) =>
      intent.expectedRevision === undefined
        ? client.create(intent.body, { idempotencyKey, signal })
        : client.update(profileId, intent.expectedRevision, intent.body, { signal }),
  });
  const retireCommand = useCommand({
    send: (value: EventWorkerProfileRecord, { signal }) =>
      client.retire(value.id, value.revision, { signal }),
  });
  useEffect(() => {
    mounted.current = true;
    return () => {
      mounted.current = false;
    };
  }, []);
  useEffect(() => {
    document.title = 'Event Worker Profile · CMA';
    return () => {
      document.title = 'CMA';
    };
  }, []);
  useEffect(() => {
    if (profileId === 'new') return;
    const abort = new AbortController();
    void client
      .get(profileId, { signal: abort.signal })
      .then(async (value) => {
        if (abort.signal.aborted) return;
        setRecord(value);
        const source = pending.current?.body ?? value.source;
        const choices = await Promise.allSettled(
          kinds.map(async (kind) => {
            const reference = source[`${kind}_profile`];
            const revision = await profiles.readProfile(
              kind,
              { ...reference, name: kind, source: 'own' },
              { signal: abort.signal },
            );
            return [kind, revision] as const;
          }),
        );
        if (abort.signal.aborted) return;
        const draft = workerDraft(source);
        for (const choice of choices) {
          if (choice.status === 'fulfilled') {
            const [kind, revision] = choice.value;
            draft.policy[kind] = revision;
          }
        }
        reset(draft);
        setConflict(false);
        setLoading(false);
        setError(
          choices.some((choice) => choice.status === 'rejected')
            ? 'Some source profiles are unavailable. The saved worker configuration is retained; select available sources to save a new revision.'
            : undefined,
        );
      })
      .catch((failure: unknown) => {
        if (!abort.signal.aborted) {
          setLoading(false);
          setError(problem(failure));
        }
      });
    return () => abort.abort();
  }, [client, profiles, profileId, reload, reset]);
  function nextRead() {
    setLoading(true);
    setError(undefined);
    setReload((n) => n + 1);
  }

  async function save(body?: EventWorkerProfileInput) {
    if (
      activeRequest.current ||
      loading ||
      recovery.error ||
      revisionConflict ||
      record?.retired_at != null
    )
      return;
    const intent =
      pending.current ??
      (body && { key: crypto.randomUUID(), expectedRevision: record?.revision, body });
    if (!intent) return;

    activeRequest.current = true;
    setBusy(true);
    setError(undefined);
    try {
      try {
        retainIntent(viewerId, profileId, intent);
      } catch {
        setError(
          'Browser storage could not retain this save. Restore storage access and try again.',
        );
        return;
      }
      pending.current = intent;
      try {
        const value = await command.run(intent, intent.key);
        clearIntent(viewerId, profileId);
        pending.current = undefined;
        if (!mounted.current) return;
        setRecord(value);
        setUncertain(false);
        onNavigate({ kind: 'event_worker_profile', profileId: value.id });
      } catch (failure) {
        if (definiteRefusal(failure)) {
          try {
            clearIntent(viewerId, profileId);
          } catch {
            if (!mounted.current) return;
            setUncertain(true);
            setError(
              'Browser storage could not clear the retained save. Restore storage access and try again.',
            );
            return;
          }
          pending.current = undefined;
          if (!mounted.current) return;
          setUncertain(false);
          if (
            failure instanceof ApiError &&
            failure.status === 409 &&
            intent.expectedRevision !== undefined
          ) {
            setConflict(true);
            setError(
              'The saved revision changed. Reload the saved profile before submitting another revision.',
            );
            return;
          }
        } else {
          if (!mounted.current) return;
          setUncertain(true);
        }
        setError(problem(failure));
      }
    } finally {
      activeRequest.current = false;
      if (mounted.current) setBusy(false);
    }
  }
  const retire = async () => {
    if (!record || activeRequest.current || loading || uncertain || revisionConflict) return;
    activeRequest.current = true;
    setBusy(true);
    setError(undefined);
    try {
      await retireCommand.run(record);
      if (mounted.current) onNavigate({ kind: 'event_worker_profiles' });
    } catch (failure) {
      if (mounted.current) setError(problem(failure));
    } finally {
      activeRequest.current = false;
      if (mounted.current) setBusy(false);
    }
  };
  const locked =
    busy || loading || uncertain || recovery.error !== undefined || record?.retired_at != null;
  return (
    <section className="profile-editor">
      <header className="profile-editor__header">
        <h1>{profileId === 'new' ? 'New Event Worker Profile' : name || 'Event Worker Profile'}</h1>
        <Button onClick={() => onNavigate({ kind: 'event_worker_profiles' })}>
          Back to profiles
        </Button>
      </header>
      <p>
        Choose published CMA profiles. Each save pins their complete configuration; existing Bots
        keep their selected revision.
      </p>
      {uncertain ? (
        <p role="status">
          A previous save needs confirmation. Retry the same save to recover its result.
        </p>
      ) : null}
      {loading ? <p role="status">Loading profile</p> : null}
      {error === undefined ? null : (
        <div role="alert">
          <p>{error}</p>
          {revisionConflict ? (
            <Button onClick={nextRead}>Reload saved profile</Button>
          ) : profileId !== 'new' && record === undefined ? (
            <Button onClick={nextRead}>Try again</Button>
          ) : null}
        </div>
      )}
      {record?.retired_at != null ? (
        <p>This profile is retired. Existing Bots retain their configuration.</p>
      ) : null}
      {record === undefined && profileId !== 'new' ? null : (
        <>
          <Form
            noValidate
            invalidSubmit={submitCount}
            onSubmit={(event) => {
              if (pending.current) {
                event.preventDefault();
                void save();
                return;
              }
              void form.handleSubmit(save)(event);
            }}
          >
            <section className="profile-editor__band">
              <Controller
                control={control}
                name="name"
                render={({ field: { ref, onBlur, ...field } }) => (
                  <FormField
                    label="Name"
                    className="profile-field"
                    revision={field.value}
                    state={fieldState(field.value, errors.name?.message)}
                  >
                    {(binding) => (
                      <Input
                        {...field}
                        {...binding}
                        ref={(element) => {
                          binding.ref(element);
                          ref(element);
                        }}
                        onBlur={(event) => {
                          binding.onBlur(event);
                          onBlur();
                        }}
                        disabled={locked}
                        maxLength={80}
                      />
                    )}
                  </FormField>
                )}
              />
              <Controller
                control={control}
                name="description"
                render={({ field: { ref, onBlur, ...field } }) => (
                  <FormField
                    label="Description"
                    className="profile-field"
                    revision={field.value}
                    state={fieldState(field.value, errors.description?.message)}
                  >
                    {(binding) => (
                      <textarea
                        {...field}
                        {...binding}
                        ref={(element) => {
                          binding.ref(element);
                          ref(element);
                        }}
                        onBlur={(event) => {
                          binding.onBlur(event);
                          onBlur();
                        }}
                        className="profile-textarea"
                        rows={3}
                        disabled={locked}
                        maxLength={2000}
                      />
                    )}
                  </FormField>
                )}
              />
            </section>
            {kinds.map((kind) => (
              <Controller
                key={kind}
                control={control}
                name={`policy.${kind}`}
                render={({ field }) => {
                  const message = errors.policy?.[kind]?.message;
                  const heading = `${fieldPrefix}-${kind}`;
                  const feedback = `${heading}-error`;
                  return (
                    <section
                      className="profile-editor__band"
                      aria-labelledby={heading}
                      aria-describedby={message ? feedback : undefined}
                      aria-invalid={message ? true : undefined}
                      tabIndex={-1}
                    >
                      <h2 id={heading}>{policyLabels[kind]}</h2>
                      {message ? <p id={feedback}>{message}</p> : null}
                      <ProfilePicker
                        client={profiles}
                        kind={kind}
                        personalOnly
                        value={field.value ?? undefined}
                        disabled={locked}
                        onChange={(value) => field.onChange(value ?? null)}
                      />
                    </section>
                  );
                }}
              />
            ))}
            {record === undefined ? null : (
              <p>
                Saved revision {record.revision} · {record.profile.model.model}
              </p>
            )}
            {record?.retired_at == null ? (
              <Button
                type="submit"
                variant="primary"
                disabled={busy || loading || recovery.error !== undefined || revisionConflict}
              >
                {busy
                  ? 'Saving…'
                  : uncertain
                    ? 'Retry the same save'
                    : record
                      ? 'Save new revision'
                      : 'Create worker profile'}
              </Button>
            ) : null}
          </Form>
          {record !== undefined && record.retired_at === null ? (
            <section className="profile-editor__band">
              <h2>Retire profile</h2>
              <p>
                Remove this profile from new Bot choices. Saved revisions and existing Bots remain
                available.
              </p>
              {confirmRetire ? (
                <>
                  <Button
                    disabled={busy || loading || uncertain || revisionConflict}
                    onClick={() => void retire()}
                  >
                    Confirm retirement
                  </Button>
                  <Button disabled={busy} onClick={() => setConfirmRetire(false)}>
                    Cancel
                  </Button>
                </>
              ) : (
                <Button
                  disabled={busy || loading || uncertain || revisionConflict}
                  onClick={() => setConfirmRetire(true)}
                >
                  Retire profile
                </Button>
              )}
            </section>
          ) : null}
        </>
      )}
    </section>
  );
}
