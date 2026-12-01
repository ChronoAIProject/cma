import { useLayoutEffect, useRef } from 'react';
import { Button } from '../ui/Button';
import { OwnerPolicyFields } from './OwnerPolicyFields';
import { SpendField } from './SpendField';
import { blankOwner, exactAmount, type SpendBudget } from './spendBudget';
import type { ChangeSpendBudget, SpendErrors } from './spendValidation';

type Props = {
  readonly budget: SpendBudget;
  readonly disabled: boolean;
  readonly requestWritesAvailable: boolean;
  readonly errors: SpendErrors;
  readonly onChange: ChangeSpendBudget;
};

type PendingFocus = { readonly kind: 'row'; readonly index: number } | { readonly kind: 'add' };

function useListRowFocus(rowCount: number) {
  const containerRef = useRef<HTMLDivElement>(null);
  const addButtonRef = useRef<HTMLButtonElement>(null);
  const pendingFocus = useRef<PendingFocus | null>(null);

  useLayoutEffect(() => {
    const target = pendingFocus.current;
    if (!target) return;
    pendingFocus.current = null;
    if (target.kind === 'row') {
      const rows = Array.from(containerRef.current?.children ?? []).filter(
        (element) => element.getAttribute('role') === 'group',
      );
      const control = rows[target.index]?.querySelector<HTMLElement>(
        'input:not(:disabled), button:not(:disabled)',
      );
      if (control) {
        control.focus();
        return;
      }
    }
    addButtonRef.current?.focus();
  }, [rowCount]);

  return {
    containerRef,
    addButtonRef,
    focusAfterAdd: () => {
      pendingFocus.current = { kind: 'row', index: rowCount };
    },
    focusAfterRemove: (removedIndex: number) => {
      const nextCount = rowCount - 1;
      pendingFocus.current =
        nextCount > 0
          ? { kind: 'row', index: Math.min(removedIndex, nextCount - 1) }
          : { kind: 'add' };
    },
  };
}

export function OwnerOverridesEditor({
  budget,
  disabled,
  errors,
  onChange,
}: Omit<Props, 'requestWritesAvailable'>) {
  const { containerRef, addButtonRef, focusAfterAdd, focusAfterRemove } = useListRowFocus(
    budget.owners.length,
  );
  return (
    <div ref={containerRef}>
      {errors.owners ? (
        <p role="alert" className="operator-failure">
          {errors.owners}
        </p>
      ) : null}
      {budget.owners.map((entry, index) => {
        const path = `owners.${index}`;
        const replace = (updated: typeof entry, field: string) =>
          onChange(
            { ...budget, owners: budget.owners.map((row, i) => (i === index ? updated : row)) },
            field,
          );
        return (
          <div key={index} role="group" aria-label={`Owner override ${index + 1}`}>
            <h4>Owner override {index + 1}</h4>
            <SpendField
              label={`Owner override ${index + 1}: owner ID`}
              value={entry.owner}
              disabled={disabled}
              error={errors[`${path}.owner`]}
              onChange={(owner) => replace({ ...entry, owner }, `${path}.owner`)}
            />
            <OwnerPolicyFields
              value={entry.policy}
              path={`${path}.policy`}
              labelPrefix={`Owner override ${index + 1}: `}
              disabled={disabled}
              errors={errors}
              onChange={(policy, field) => replace({ ...entry, policy }, field)}
            />
            <Button
              disabled={disabled}
              onClick={() => {
                focusAfterRemove(index);
                onChange(
                  { ...budget, owners: budget.owners.filter((_, i) => i !== index) },
                  { list: 'owners', removedIndex: index },
                );
              }}
            >
              Remove owner override {index + 1}
            </Button>
          </div>
        );
      })}
      <Button
        ref={addButtonRef}
        disabled={disabled || budget.owners.length >= 1024}
        onClick={() => {
          focusAfterAdd();
          onChange({ ...budget, owners: [...budget.owners, { owner: '', policy: blankOwner() }] });
        }}
      >
        Add owner override
      </Button>
    </div>
  );
}

export function RequestModelsEditor({
  budget,
  disabled,
  requestWritesAvailable,
  errors,
  onChange,
}: Props) {
  const models = budget.request_models ?? [];
  const requestDisabled = disabled || !requestWritesAvailable;
  const { containerRef, addButtonRef, focusAfterAdd, focusAfterRemove } = useListRowFocus(
    models.length,
  );
  return (
    <div ref={containerRef}>
      {errors.request_models ? (
        <p role="alert" className="operator-failure">
          {errors.request_models}
        </p>
      ) : null}
      {models.map((entry, index) => {
        const path = `request_models.${index}`;
        const replace = (updated: typeof entry, field: string) =>
          onChange(
            { ...budget, request_models: models.map((row, i) => (i === index ? updated : row)) },
            `${path}.${field}`,
          );
        return (
          <div key={index} role="group" aria-label={`Request model ${index + 1}`}>
            <div className="operator-settings-grid">
              <SpendField
                label={`Request model ${index + 1}: model name`}
                value={entry.model}
                disabled={requestDisabled}
                error={errors[`${path}.model`]}
                onChange={(model) => replace({ ...entry, model }, 'model')}
              />
              <SpendField
                label={`Request model ${index + 1}: input overhead (tokens)`}
                value={entry.input_overhead_tokens}
                disabled={requestDisabled}
                error={errors[`${path}.input_overhead_tokens`]}
                numeric
                onChange={(text) =>
                  replace(
                    { ...entry, input_overhead_tokens: exactAmount(text) },
                    'input_overhead_tokens',
                  )
                }
              />
            </div>
            <Button
              disabled={requestDisabled}
              onClick={() => {
                focusAfterRemove(index);
                onChange(
                  { ...budget, request_models: models.filter((_, i) => i !== index) },
                  { list: 'request_models', removedIndex: index },
                );
              }}
            >
              Remove request model {index + 1}
            </Button>
          </div>
        );
      })}
      <Button
        ref={addButtonRef}
        disabled={requestDisabled || models.length >= 64}
        onClick={() => {
          focusAfterAdd();
          onChange({
            ...budget,
            request_models: [...models, { model: '', input_overhead_tokens: '' }],
          });
        }}
      >
        Add request model
      </Button>
    </div>
  );
}
