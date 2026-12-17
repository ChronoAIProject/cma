import { useLayoutEffect, useRef } from 'react';
import { Button } from '../ui/Button';
import { useEditableList } from '../ui/focus/useEditableList';
import { useFocusRecovery } from '../ui/focus/useFocusRecovery';
import { focusable } from '../ui/plate';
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

// The form copies its values, so compare row content to retain focus keys.
function sameSpendRow(left: unknown, right: unknown): boolean {
  return JSON.stringify(left) === JSON.stringify(right);
}

function useListRowFocus(keys: readonly string[], canAdd: boolean) {
  const containerRef = useRef<HTMLDivElement>(null);
  const addButtonRef = useRef<HTMLButtonElement>(null);
  const pendingAdd = useRef(false);
  const { itemRef } = useFocusRecovery({
    rootRef: containerRef,
    keys,
    fallbackRef: canAdd ? addButtonRef : containerRef,
  });

  useLayoutEffect(() => {
    if (!pendingAdd.current) return;
    pendingAdd.current = false;
    const row = addButtonRef.current?.previousElementSibling;
    if (!(row instanceof HTMLElement)) return;
    // Adding is an explicit entry into a new editor.
    focusable(row)[0]?.focus();
  }, [keys.length]);

  return {
    containerRef,
    addButtonRef,
    itemRef,
    focusAfterAdd: () => {
      pendingAdd.current = true;
    },
  };
}

export function OwnerOverridesEditor({
  budget,
  disabled,
  errors,
  onChange,
  showDayTimezoneHelp,
}: Omit<Props, 'requestWritesAvailable'> & { readonly showDayTimezoneHelp?: boolean }) {
  const list = useEditableList(
    budget.owners,
    (owners, edit: Parameters<ChangeSpendBudget>[1]) => onChange({ ...budget, owners }, edit),
    sameSpendRow,
  );
  const canAdd = !disabled && budget.owners.length < 1024;
  const { containerRef, addButtonRef, itemRef, focusAfterAdd } = useListRowFocus(list.keys, canAdd);
  return (
    <div ref={containerRef} tabIndex={-1}>
      {errors.owners ? (
        <p role="alert" className="operator-failure">
          {errors.owners}
        </p>
      ) : null}
      {budget.owners.map((entry, index) => {
        const path = `owners.${index}`;
        const key = list.keys[index]!;
        return (
          <div key={key} ref={itemRef(key)} role="group" aria-label={`Owner override ${index + 1}`}>
            <h4>Owner override {index + 1}</h4>
            <SpendField
              label={`Owner override ${index + 1}: owner ID`}
              value={entry.owner}
              disabled={disabled}
              error={errors[`${path}.owner`]}
              onChange={(owner) => list.update(index, { ...entry, owner }, `${path}.owner`)}
            />
            <OwnerPolicyFields
              value={entry.policy}
              showDayTimezoneHelp={showDayTimezoneHelp}
              path={`${path}.policy`}
              labelPrefix={`Owner override ${index + 1}: `}
              disabled={disabled}
              errors={errors}
              onChange={(policy, field) => list.update(index, { ...entry, policy }, field)}
            />
            <Button
              variant="danger"
              size="sm"
              placement="operator-spend-action"
              disabled={disabled}
              onClick={() => list.remove(index, { list: 'owners', removedIndex: index })}
            >
              Remove owner override {index + 1}
            </Button>
          </div>
        );
      })}
      <Button
        variant="outline"
        size="sm"
        placement="operator-list-add"
        ref={addButtonRef}
        disabled={!canAdd}
        onClick={() => {
          focusAfterAdd();
          list.add({ owner: '', policy: blankOwner() });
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
  const models = budget.request_models ?? emptyModels;
  const requestDisabled = disabled || !requestWritesAvailable;
  const list = useEditableList(
    models,
    (request_models, edit: Parameters<ChangeSpendBudget>[1]) =>
      onChange({ ...budget, request_models }, edit),
    sameSpendRow,
  );
  const canAdd = !requestDisabled && models.length < 64;
  const { containerRef, addButtonRef, itemRef, focusAfterAdd } = useListRowFocus(list.keys, canAdd);
  return (
    <div ref={containerRef} tabIndex={-1}>
      {errors.request_models ? (
        <p role="alert" className="operator-failure">
          {errors.request_models}
        </p>
      ) : null}
      {models.map((entry, index) => {
        const path = `request_models.${index}`;
        const key = list.keys[index]!;
        const replace = (updated: typeof entry, field: string) =>
          list.update(index, updated, `${path}.${field}`);
        return (
          <div key={key} ref={itemRef(key)} role="group" aria-label={`Request model ${index + 1}`}>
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
              variant="danger"
              size="sm"
              placement="operator-spend-action"
              disabled={requestDisabled}
              onClick={() => list.remove(index, { list: 'request_models', removedIndex: index })}
            >
              Remove request model {index + 1}
            </Button>
          </div>
        );
      })}
      <Button
        variant="outline"
        size="sm"
        placement="operator-list-add"
        ref={addButtonRef}
        disabled={!canAdd}
        onClick={() => {
          focusAfterAdd();
          list.add({ model: '', input_overhead_tokens: '' });
        }}
      >
        Add request model
      </Button>
    </div>
  );
}

const emptyModels: NonNullable<SpendBudget['request_models']> = [];
