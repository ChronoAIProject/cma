import { AsyncStatus } from '../ui/AsyncStatus';
import { useId, useRef } from 'react';
import type { AgentModelOption, AgentSettingsView } from '../api/client';
import { Button } from '../ui/Button';
import { useFocusRecovery } from '../ui/focus/useFocusRecovery';
import { Popover } from '../ui/Popover';
import { IconChevronUpOutline14, IconRefreshOutline14, IconSparkle16 } from '../ui/icons';
import { EffortSlider } from './EffortSlider';
import styles from './ModelEffortPicker.module.css';
import { EFFORT_STOPS, effortLabel, modelEntries, modelLabel } from './settingsChoices';

/** What the catalog says about choosing a model, under the model row. */
function CatalogNotice({
  models,
  loading,
  error,
  onRetry,
}: {
  readonly models: readonly AgentModelOption[];
  readonly loading: boolean;
  readonly error?: string;
  readonly onRetry: () => void;
}) {
  if (loading) return <AsyncStatus kind="loading" message="Loading available models…" />;
  if (error !== undefined)
    return (
      <div role="alert" className="model-effort__catalog-error">
        <p>{error}</p>
        <Button size="sm" onClick={onRetry}>
          Retry models
        </Button>
      </div>
    );
  if (models.length === 0)
    return <AsyncStatus kind="empty" message="No models are available for this Agent." />;
  if (models.every((model) => !model.available))
    return (
      <AsyncStatus
        kind="empty"
        message="Model changes are unavailable for this Agent. You can still change reasoning effort."
      />
    );
  return null;
}

export function ModelEffortPicker({
  open,
  onOpenChange,
  value,
  saved,
  models,
  modelsLoading,
  modelsError,
  onRetryModels,
  disabled,
  onChange,
}: {
  readonly open: boolean;
  readonly onOpenChange: (open: boolean) => void;
  readonly value: AgentSettingsView;
  /** The Agent's confirmed settings, which Reset returns to. */
  readonly saved?: AgentSettingsView;
  readonly models: readonly AgentModelOption[];
  readonly modelsLoading: boolean;
  readonly modelsError?: string;
  readonly onRetryModels: () => void;
  /** An update is pending or retained, so the controls hold. */
  readonly disabled: boolean;
  readonly onChange: (value: AgentSettingsView) => void;
}) {
  const group = useId();
  const model = modelLabel(models, value.model);
  const entries = modelEntries(models, value.model, !modelsLoading && modelsError === undefined);
  const list = useRef<HTMLDivElement>(null);
  const { itemRef } = useFocusRecovery({
    rootRef: list,
    keys: entries.map((option) => option.id),
    fallbackRef: list,
    active: open,
  });
  const effort = effortLabel(value.reasoning_effort);
  const matchesSaved =
    saved === undefined ||
    (saved.model === value.model && saved.reasoning_effort === value.reasoning_effort);
  return (
    <Popover
      open={open}
      label="Model and reasoning effort"
      placement={styles.placement}
      cardClassName="model-effort"
      side="top"
      align="start"
      onClose={() => onOpenChange(false)}
      anchor={(trigger) => (
        <button
          {...trigger}
          type="button"
          className="composer-chip"
          aria-label={`Model and reasoning effort: ${model}, ${effort}`}
          title={`Model: ${model} · Reasoning effort: ${effort}`}
          onClick={() => onOpenChange(!open)}
        >
          <IconSparkle16 className="model-effort__icon" />
          <span className={`composer-chip__label ${styles.label}`}>
            {model} <span className={styles.effort}>{effort}</span>
          </span>
          <IconChevronUpOutline14 className={`composer-chip__caret ${styles.caret}`} />
        </button>
      )}
    >
      <div
        ref={list}
        tabIndex={-1}
        className="model-effort__list"
        role="radiogroup"
        aria-label="Model"
      >
        {entries.map((option, index) => (
          <label ref={itemRef(option.id)} className="model-effort__model" key={option.id}>
            <input
              type="radio"
              name={group}
              value={option.id}
              checked={option.id === value.model}
              disabled={disabled || modelsLoading || option.disabled}
              aria-label={option.label}
              aria-describedby={option.reason ? group + '-reason-' + index : undefined}
              onChange={() => onChange({ ...value, model: option.id })}
            />
            <span>
              {option.label}
              {option.reason ? (
                <small id={group + '-reason-' + index}>{option.reason}</small>
              ) : null}
            </span>
          </label>
        ))}
      </div>
      <div className="model-effort__catalog">
        <CatalogNotice
          models={models}
          loading={modelsLoading}
          error={modelsError}
          onRetry={onRetryModels}
        />
      </div>
      <div className="model-effort__head">
        <span>Reasoning effort</span>
        <p className="model-effort__effort">{effort}</p>
        <Button
          size="sm"
          icon={<IconRefreshOutline14 />}
          aria-label="Reset to current settings"
          title="Reset to current settings"
          disabled={disabled || matchesSaved}
          onClick={() => {
            if (saved !== undefined)
              onChange({ ...value, model: saved.model, reasoning_effort: saved.reasoning_effort });
          }}
        />
      </div>
      <EffortSlider
        label="Reasoning effort"
        value={value.reasoning_effort}
        stops={EFFORT_STOPS}
        disabled={disabled}
        onChange={(reasoning_effort) => onChange({ ...value, reasoning_effort })}
      />
    </Popover>
  );
}
