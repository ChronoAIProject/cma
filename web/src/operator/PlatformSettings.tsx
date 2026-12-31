import { Presence } from '../ui/Presence';
import { useContext, useRef, useState } from 'react';
import { useForm, useWatch } from 'react-hook-form';
import {
  ProtocolError,
  type PlatformSettings as Settings,
  type StoredPlatformSettings,
  type ReplaceSettingsRequest,
} from '@cma/client';
import { useCommand } from '../data/command';
import { Form } from '../ui/Form';
import { useFocusRecovery } from '../ui/focus/useFocusRecovery';
import { Button } from '../ui/Button';
import { IconCheckOutline16, IconRefreshOutline16 } from '../ui/icons';
import type { OperatorClient } from '../api/operator';
import { operatorFailure, type OperatorFailure } from '../data/operator/failure';
import { QueryIdentity } from '../data/queryIdentity';
import { useOperatorReadActions, usePlatformSettings } from '../data/operator/reads';
import { FailureNotice } from './records';
import { usageSettingsChanged } from '../data/usage/reads';
import {
  SETTING_FIELD_PATHS,
  revertSettingDraft,
  reviewSettingsDraft,
  settingsReviewIssues,
  settingsResolver,
  validateSettingsNumericFields,
} from './settingsDraft';
import { spendEditors } from './SpendControls';
import { SpendStatus } from './SpendStatus';
import { budgetChanged, spendBudget } from './spendBudget';
import { updateSpendErrors, validateSpendBudget, type SpendErrors } from './spendValidation';
import { SettingCard, SettingsOverview } from './SettingCard';
import { RuntimeCapacity } from './RuntimeCapacity';
import { isStoredSetting, settingsSections, showsSettingsItem } from './settingsSections';
import type { SettingsItemId, SettingsSection } from './settingsSections';
import {
  clearSpendSectionErrors,
  SettingsSectionAlerts,
  UnsavedSectionsNotice,
} from './settingsSectionAlerts';
import { settingsInventory } from './settingsInventory';
import { settingEditors } from './settingsEditors';
import { SettingsDraftGuard } from './SettingsDraftGuard';
import { AutoPauseControls } from './AutoPauseControls';
import { spendAvailability, type SpendAvailability } from './spendAvailability';

interface SettingsProps {
  readonly client: OperatorClient;
  readonly canReadAudit?: boolean;
  readonly section?: SettingsSection;
  readonly item?: SettingsItemId;
}

export function PlatformSettings(props: SettingsProps) {
  const read = usePlatformSettings(props.client);
  return <PlatformSettingsView {...props} read={read} />;
}

export function PlatformSettingsView({
  client,
  canReadAudit = false,
  section,
  item,
  read,
}: SettingsProps & { readonly read: ReturnType<typeof usePlatformSettings> }) {
  const title = settingsSections.find(({ id }) => id === section)?.label ?? 'Platform settings';
  // The items of other panels hide these settings; they stay mounted to keep the page's draft.
  const hidden = item !== undefined && item !== 'spend-status' && !isStoredSetting(item);
  const stored = read.editorBasis;
  const failure = read.isFetching || read.error === null ? undefined : operatorFailure(read.error);
  const heading = useRef<HTMLHeadingElement>(null);
  const rootRef = useRef<HTMLElement>(null);
  const { itemRef } = useFocusRecovery({
    rootRef,
    keys: ['retry'],
    fallbackRef: heading,
  });
  return (
    <section
      ref={rootRef}
      tabIndex={-1}
      hidden={hidden}
      className="operator-settings"
      aria-label={title}
    >
      <h2 ref={heading} tabIndex={-1}>
        {title}
      </h2>
      <FailureNotice failure={failure} />
      {failure === undefined ? null : (
        <Button
          variant="outline"
          size="sm"
          icon={<IconRefreshOutline16 />}
          ref={itemRef('retry')}
          onClick={() => void read.refetch()}
        >
          Retry settings
        </Button>
      )}
      {stored === undefined && failure === undefined ? (
        <div className="operator-skeleton" role="status" aria-label="Loading settings">
          <span />
          <span />
          <span />
        </div>
      ) : null}
      {stored === undefined ? null : (
        <SettingsEditor
          key={read.editorScope}
          client={client}
          initial={stored}
          observation={read}
          section={section}
          item={item}
          canReadAudit={canReadAudit}
        />
      )}
    </section>
  );
}

function SettingsEditor({
  client,
  initial,
  observation,
  canReadAudit,
  section,
  item,
}: {
  readonly client: OperatorClient;
  readonly initial: StoredPlatformSettings;
  readonly section?: SettingsSection;
  readonly item?: SettingsItemId;
  readonly observation: Pick<
    ReturnType<typeof usePlatformSettings>,
    'data' | 'error' | 'errorUpdateCount' | 'isFetching'
  >;
  readonly canReadAudit: boolean;
}) {
  const authority = useContext(QueryIdentity);
  const reads = useOperatorReadActions(client);
  const [availability, setAvailability] = useState<
    SpendAvailability & Pick<StoredPlatformSettings, 'concurrency_defaults' | 'runtime_capacity'>
  >(initial);
  const { owner_day_timezones: ownerDayTimezones, concurrency_defaults: defaults } = availability;
  const form = useForm<{ settings: Settings }>({
    defaultValues: { settings: initial.settings },
    shouldFocusError: false,
    resolver: settingsResolver,
  });
  const { isDirty, errors: formErrors } = form.formState;
  const draft = useWatch({ control: form.control, name: 'settings' });
  const command = useCommand({
    send: (input: ReplaceSettingsRequest, { signal }) =>
      client.admin.replaceSettings(input, { signal }),
  });
  const [base, setBase] = useState<Settings>(initial.settings);
  const [revision, setRevision] = useState(initial.revision);
  const [changes, setChanges] = useState(initial.setting_changes);
  const [reviewSnapshot, setReviewSnapshot] = useState<StoredPlatformSettings>();
  const [reviewedReadErrors, setReviewedReadErrors] = useState(observation.errorUpdateCount);
  const [failure, setFailure] = useState<OperatorFailure>();
  const [busy, setBusy] = useState(false);
  const [refreshing, setRefreshing] = useState(false);
  const [saved, setSaved] = useState(false);
  const [needsReview, setNeedsReview] = useState<'draft' | 'write'>();
  // A successful retry makes a new basis available. Only explicit review adopts it.
  const reconnectReview = reviewedReadErrors !== observation.errorUpdateCount;
  const reviewRequired = reconnectReview || needsReview !== undefined;
  const refreshed = observation.error === null && !observation.isFetching;
  const current = reconnectReview ? (refreshed ? observation.data : undefined) : reviewSnapshot;
  const [spendErrors, setSpendErrors] = useState<SpendErrors>({});
  const [validationAttempt, setValidationAttempt] = useState(0);
  const submitting = useRef(false);
  // PUT restores an omitted policy before the backend evaluates the write gates.
  const effectiveBudget = draft.model_budget === undefined ? base.model_budget : draft.model_budget;
  const { edit: writesAvailable, save: canSave } = spendAvailability(availability, effectiveBudget);
  const spendSaveBlocked = !canSave;
  const numericErrors = validateSettingsNumericFields(draft);
  const hasNumericErrors = Object.keys(numericErrors).length > 0;
  const update = (value: Settings) => {
    form.setValue('settings', value, { shouldDirty: true });
    form.clearErrors();
    setSaved(false);
  };
  const reread = async () => {
    try {
      const latest = await reads.settings();
      if (!authority.canRead()) return;
      setReviewSnapshot(latest);
      setAvailability(latest);
    } catch (error) {
      if (error instanceof ProtocolError) setAvailability({});
      setFailure(operatorFailure(error));
    }
  };
  const refresh = async () => {
    if (!authority.canRead() || submitting.current) return;
    // Uncertain writes still require review even when the visible draft is clean.
    const retainDraft = needsReview === 'write' || isDirty;
    submitting.current = true;
    setRefreshing(true);
    setBusy(true);
    setFailure(undefined);
    try {
      const latest = await reads.settings();
      if (!authority.canRead()) return;
      setAvailability(latest);
      if (retainDraft) {
        setReviewSnapshot(latest);
        setNeedsReview(needsReview === 'write' ? 'write' : 'draft');
      } else {
        form.reset({ settings: latest.settings });
        setBase(latest.settings);
        setRevision(latest.revision);
        setChanges(latest.setting_changes);
        setReviewSnapshot(undefined);
        setNeedsReview(undefined);
        setSpendErrors({});
        setSaved(false);
      }
    } catch (error) {
      if (error instanceof ProtocolError) setAvailability({});
      setFailure(operatorFailure(error));
    } finally {
      submitting.current = false;
      setRefreshing(false);
      setBusy(false);
    }
  };
  const save = async ({ settings }: { settings: Settings }) => {
    if (
      !authority.canRead() ||
      submitting.current ||
      reviewRequired ||
      spendSaveBlocked ||
      hasNumericErrors
    )
      return;
    const budget = spendBudget(settings.model_budget);
    const errors = budget && writesAvailable ? validateSpendBudget(budget, ownerDayTimezones) : {};
    setSpendErrors(errors);
    if (Object.keys(errors).length) {
      setValidationAttempt((value) => value + 1);
      return;
    }
    submitting.current = true;
    setBusy(true);
    setFailure(undefined);
    setSaved(false);
    try {
      const stored = await command.run({ expected_revision: revision, settings });
      if (!authority.canRead()) {
        setNeedsReview('write');
        return;
      }
      form.reset({ settings: stored.settings });
      setBase(stored.settings);
      setRevision(stored.revision);
      setChanges(stored.setting_changes);
      setAvailability(stored);
      setReviewSnapshot(undefined);
      setSaved(true);
      usageSettingsChanged();
    } catch (error) {
      if (!authority.canRead()) {
        setNeedsReview('write');
        return;
      }
      const problem = operatorFailure(error);
      setFailure(problem);
      if (problem.code === 'model_budget_writes_unavailable') setAvailability({});
      if (problem.conflict || problem.uncertain) {
        setNeedsReview('write');
        await reread();
      }
    } finally {
      submitting.current = false;
      setBusy(false);
    }
  };
  const disabled = busy;
  const reviewIssues = settingsReviewIssues(base, draft, current?.settings);
  const fieldError = (path: string) =>
    numericErrors[path] ??
    (failure?.field?.replace(/^settings\./, '') === path ? failure.message : undefined);
  const displayed = current ?? { revision, settings: base, setting_changes: changes };
  const inventory = settingsInventory(displayed.settings, defaults);
  const visible = (id: string) => !section || showsSettingsItem(section, item, id);
  // A panel item shows only its panel; the stored setting cards stay mounted and hidden.
  const panel = item !== undefined && !isStoredSetting(item);
  const acceptCurrent = (latest: StoredPlatformSettings, retainDraft: boolean) => {
    const reviewed = retainDraft ? reviewSettingsDraft(base, draft, latest.settings) : undefined;
    form.reset({ settings: latest.settings });
    if (reviewed) form.setValue('settings', reviewed, { shouldDirty: true });
    setBase(latest.settings);
    setRevision(latest.revision);
    setChanges(latest.setting_changes);
    setAvailability(latest);
    setReviewSnapshot(undefined);
    setNeedsReview(undefined);
    setReviewedReadErrors(observation.errorUpdateCount);
    setFailure(undefined);
    setSpendErrors({});
  };
  const cancelScalar = (id: string) => {
    const restored = revertSettingDraft(base, draft, id);
    if (JSON.stringify(restored) !== JSON.stringify(draft)) update(restored);
    const path = SETTING_FIELD_PATHS[id];
    if (path && failure?.field?.replace(/^settings\./, '') === path) setFailure(undefined);
  };
  const editors = settingEditors(draft, disabled, fieldError, update, cancelScalar, defaults);
  const spend = spendEditors({
    value: draft.model_budget,
    persisted: spendBudget(base.model_budget),
    disabled: disabled || !writesAvailable,
    writesAvailable,
    requestWritesAvailable: availability.model_request_budget_writes_available === true,
    platformWritesAvailable: availability.platform_spend_writes_available === true,
    showDayTimezoneHelp: ownerDayTimezones !== undefined,
    errors: spendErrors,
    onChange: (model_budget, edit) => {
      update({ ...draft, model_budget });
      setSpendErrors((previous) =>
        updateSpendErrors(
          previous,
          spendBudget(draft.model_budget),
          model_budget,
          edit,
          ownerDayTimezones,
        ),
      );
    },
    onCancelSection: (section, model_budget) => {
      if (budgetChanged(draft.model_budget, model_budget)) {
        update({ ...draft, model_budget });
      }
      setSpendErrors((previous) =>
        Object.keys(previous).length === 0
          ? previous
          : clearSpendSectionErrors(previous, section, model_budget, ownerDayTimezones),
      );
    },
  });
  const hasSpendErrors = Object.keys(spendErrors).length > 0;
  const hasUnconfirmedSave = (busy && !refreshing) || needsReview === 'write';
  const partialAvailability =
    !writesAvailable ||
    availability.model_request_budget_writes_available !== true ||
    availability.platform_spend_writes_available !== true;
  const editor = (
    <Form
      invalidSubmit={validationAttempt}
      noValidate
      onSubmit={(event) => {
        void form.handleSubmit(save, () => setValidationAttempt((value) => value + 1))(event);
      }}
    >
      {!panel && (
        <div className="operator-settings-meta">
          <span>Revision {displayed.revision}</span>
          {section && !panel && (
            <span>
              {displayed.revision === 0
                ? 'Agent Manager initial settings'
                : 'Stored platform settings'}
            </span>
          )}
          {item === undefined && (
            <SettingsOverview inventory={inventory.filter((setting) => visible(setting.id))} />
          )}
        </div>
      )}
      {!panel && <FailureNotice failure={failure} />}
      {!panel && formErrors.root?.validation?.message ? (
        <p role="alert" className="operator-failure">
          {formErrors.root.validation.message}
        </p>
      ) : null}
      <Presence>
        {!panel && reviewRequired ? (
          <div className="operator-conflict" role="status">
            <p>
              Your draft is retained.{' '}
              {current === undefined
                ? 'The current settings could not be read.'
                : `The current revision is ${current.revision}.`}
            </p>
            <div className="operator-actions">
              <Button
                variant="outline"
                size="sm"
                disabled={busy || current === undefined}
                onClick={() => {
                  if (current !== undefined) acceptCurrent(current, false);
                }}
              >
                Load current values
              </Button>
              <Button
                variant="outline"
                size="sm"
                disabled={busy || current === undefined || reviewIssues.length > 0}
                onClick={() => {
                  if (current !== undefined) acceptCurrent(current, true);
                }}
              >
                Review retained draft
              </Button>
              {current === undefined && !reconnectReview ? (
                <Button
                  variant="outline"
                  size="sm"
                  disabled={busy}
                  icon={<IconRefreshOutline16 />}
                  onClick={() => void reread()}
                >
                  Read current settings
                </Button>
              ) : null}
            </div>
            {reviewIssues.map((issue) => (
              <p key={issue}>{issue}</p>
            ))}
          </div>
        ) : null}
      </Presence>
      <div className="operator-setting-cards">
        {!item && visible('ordinary_relay_requests') && availability.runtime_capacity && (
          <RuntimeCapacity capacity={availability.runtime_capacity} />
        )}
        {inventory.map((setting) => {
          const editor = spend[setting.id] ?? editors[setting.id];
          return (
            <SettingCard
              key={setting.id}
              hidden={!visible(setting.id)}
              setting={{ ...setting, readOnly: setting.readOnly ?? editor?.readOnly }}
              change={displayed.setting_changes?.[setting.id]}
              canReadAudit={canReadAudit}
              disabled={disabled}
              onCancel={editor?.onCancel}
              showCancel={editor?.showCancel}
            >
              {editor?.editor}
            </SettingCard>
          );
        })}
      </div>
      {!panel && partialAvailability ? (
        <div className="operator-actions">
          <Button
            variant="outline"
            size="sm"
            disabled={busy || reconnectReview}
            onClick={() => void refresh()}
          >
            Refresh settings availability
          </Button>
          {spendSaveBlocked ? (
            <p role="status">
              Saving settings is not available yet for this spend policy. Your changes are retained.
            </p>
          ) : null}
        </div>
      ) : null}
      {visible('spend-status') && <SpendStatus client={client} disabled={disabled} />}
      {visible('auto_pause') && (
        <section className="operator-settings-tools" aria-label="Idle Sandbox operations">
          <h3>Idle Sandbox operations</h3>
          <AutoPauseControls client={client} disabled={disabled} key={revision} />
        </section>
      )}
      {!panel && (
        <>
          <SettingsSectionAlerts
            section={section}
            item={item}
            numericErrors={numericErrors}
            spendErrors={spendErrors}
          />
          <div className="operator-actions operator-settings-save">
            {isDirty && <span>Unsaved changes</span>}
            <Button
              type="submit"
              variant="primary"
              disabled={
                busy || reviewRequired || spendSaveBlocked || hasNumericErrors || hasSpendErrors
              }
              icon={<IconCheckOutline16 />}
            >
              {refreshing ? 'Refreshing' : busy ? 'Saving' : 'Save settings'}
            </Button>
            <UnsavedSectionsNotice section={section} item={item} base={base} draft={draft} />
            <Presence>
              {saved ? <p role="status">Settings saved at revision {revision}.</p> : null}
            </Presence>
          </div>
        </>
      )}
    </Form>
  );
  return (
    <>
      <SettingsDraftGuard
        protectedChanges={isDirty || hasUnconfirmedSave}
        unconfirmed={hasUnconfirmedSave}
        discard={() => {
          form.reset({ settings: base });
          setNeedsReview(undefined);
        }}
      />
      {authority.ready && editor}
    </>
  );
}
