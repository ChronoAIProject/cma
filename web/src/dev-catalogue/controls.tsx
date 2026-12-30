import styles from './catalogue.module.css';
import { useId, useState } from 'react';
import { AsyncStatus } from '../ui/AsyncStatus';
import { Button, PressButton, type ButtonVariant } from '../ui/Button';
import { Checkbox } from '../ui/Checkbox';
import { Form } from '../ui/Form';
import { Input, SearchInput } from '../ui/Input';
import { Picker } from '../ui/Picker';
import { Pill } from '../ui/Pill';
import { InlineConfirm } from '../ui/InlineConfirm';
import { FieldFrame, FormField } from '../ui/forms/FormField';
import { fieldState } from '../ui/forms/fieldBinding';
import { IconPlusOutline16, IconSearchOutline16 } from '../ui/icons';
import { Sample, type Example } from './example';
import { ActionExamples, RecipientExamples } from './asyncExamples';

function CheckboxExample() {
  const [checked, setChecked] = useState(false);
  return (
    <div>
      <Checkbox
        label="Enable updates"
        checked={checked}
        onChange={setChecked}
        aria-invalid={!checked || undefined}
        aria-describedby={checked ? undefined : 'sample-checkbox-error'}
      />
      {checked ? null : <p id="sample-checkbox-error">Confirm to continue</p>}
    </div>
  );
}

const buttonVariants: readonly ButtonVariant[] = ['ghost', 'outline', 'danger'];
const options = [
  { value: 'recent', label: 'Recent' },
  { value: 'name', label: 'Name' },
  { value: 'priority', label: 'Priority', unavailable: 'No priorities assigned' },
];
const noop = () => undefined;

function PressButtonExample() {
  const description = useId();
  return (
    <Sample state="Focusable while unavailable">
      <PressButton held aria-describedby={description}>
        New agent
      </PressButton>
      <p id={description}>Switch to Personal to create an Agent.</p>
    </Sample>
  );
}

function HeldButtonExample() {
  const description = useId();
  const [held, setHeld] = useState(false);
  const [saved, setSaved] = useState(0);
  return (
    <Sample state="Held, without losing the focus">
      <Button
        held={held}
        aria-describedby={held ? description : undefined}
        onClick={() => setSaved((count) => count + 1)}
      >
        Save changes
      </Button>
      <label>
        <input type="checkbox" checked={held} onChange={() => setHeld(!held)} /> Check the status
      </label>
      <p id={description}>
        {held ? 'The current status has to be checked first.' : `Saved ${String(saved)} times.`}
      </p>
    </Sample>
  );
}

function FormExample() {
  const fieldId = useId();
  const searchId = useId();
  const [saved, setSaved] = useState<string>();
  const [query, setQuery] = useState('');
  return (
    <Sample state="Native submit">
      <Form
        onSubmit={(event) => {
          event.preventDefault();
          const name = new FormData(event.currentTarget).get('name');
          if (typeof name === 'string') {
            setSaved(name);
            setQuery('');
          }
        }}
      >
        <FieldFrame id={fieldId} label="Example project name">
          <Input id={fieldId} name="name" required />
        </FieldFrame>
        <Button type="submit">Save sample</Button>
      </Form>
      {saved && (
        <>
          <FieldFrame id={searchId} label="Search saved project">
            <SearchInput
              id={searchId}
              value={query}
              onChange={(event) => setQuery(event.target.value)}
            />
          </FieldFrame>
          <PressButton variant="outline" onPress={() => setQuery('')}>
            Clear search
          </PressButton>
          <AsyncStatus
            kind="complete"
            message={
              saved.toLowerCase().includes(query.trim().toLowerCase())
                ? `Saved sample project “${saved}”`
                : 'No matching saved project'
            }
          />
        </>
      )}
    </Sample>
  );
}

function PickerExamples() {
  const [value, setValue] = useState('recent');
  return (
    <>
      <Sample state="Default and searchable">
        <Picker label="Sort order" value={value} options={options} onChange={setValue} />
        <Picker
          label="Find a sort order"
          value={value}
          options={options}
          onChange={setValue}
          searchable
        />
      </Sample>
      <Sample state="Disabled">
        <Picker
          label="Unavailable sort order"
          value={value}
          options={options}
          onChange={setValue}
          disabled
        />
      </Sample>
      <Sample state="Invalid">
        <Picker
          label="Invalid sort order"
          value="removed"
          options={options}
          onChange={setValue}
          invalid
          unknownValueLabel="Unavailable option"
        />
      </Sample>
    </>
  );
}

function PillExamples() {
  const [active, setActive] = useState(false);
  return (
    <Sample state="Static, unselected, selected, and disabled">
      <Pill>Static</Pill>
      <Pill active={active} onClick={() => setActive(!active)}>
        Toggle
      </Pill>
      <Pill active onClick={() => setActive(true)}>
        Selected
      </Pill>
      <Pill disabled onClick={noop}>
        Disabled
      </Pill>
    </Sample>
  );
}

function ConfirmExamples() {
  const [show, setShow] = useState(false);
  const showActions = () => setShow(false);
  return (
    <>
      <Sample state="Confirm or cancel">
        {show ? (
          <InlineConfirm
            question="Remove sample item?"
            confirmLabel="Remove"
            autoFocusCancel
            onConfirm={showActions}
            onCancel={showActions}
          />
        ) : (
          <Button onClick={() => setShow(true)}>Ask for confirmation</Button>
        )}
      </Sample>
      <Sample state="Pending and locked">
        <InlineConfirm
          question="Removing sample item…"
          confirmLabel="Removing…"
          busy
          cancelDisabled
          onConfirm={noop}
          onCancel={noop}
        />
      </Sample>
    </>
  );
}

export const controlExamples: readonly Example[] = [
  {
    name: 'Button',
    render: () => (
      <>
        <Sample state="Default">
          <Button variant="primary">Primary</Button>
          {buttonVariants.map((variant) => (
            <Button key={variant} variant={variant}>
              {variant}
            </Button>
          ))}
        </Sample>
        <Sample state="Toolbar">
          <div className={styles['catalogue-toolbar']}>
            <Button variant="toolbar">toolbar</Button>
          </div>
        </Sample>
        <Sample state="Compact and icon-only">
          <Button size="sm" icon={<IconPlusOutline16 />}>
            Add item
          </Button>
          <Button size="sm" variant="outline" icon={<IconPlusOutline16 />} aria-label="Add" />
        </Sample>
        <Sample state="Responsive size">
          <Button size="responsive" variant="primary">
            Continue
          </Button>
          <Button
            size="responsive"
            variant="outline"
            icon={<IconPlusOutline16 />}
            aria-label="Add item"
          />
          <Button size="responsive" disabled>
            Unavailable
          </Button>
        </Sample>
        <Sample state="Disabled and loading">
          <Button variant="primary" disabled>
            Disabled
          </Button>
          <Button aria-busy disabled>
            Loading…
          </Button>
        </Sample>
        <HeldButtonExample />
      </>
    ),
  },
  {
    name: 'Input',
    render: () => (
      <>
        <Sample state="Default and populated">
          <Input aria-label="Empty input" placeholder="Enter a name" />
          <Input aria-label="Search input" defaultValue="Sample" icon={<IconSearchOutline16 />} />
        </Sample>
        <Sample state="Disabled, read-only, and invalid">
          <Input aria-label="Disabled input" value="Disabled" disabled readOnly />
          <Input aria-label="Read-only input" value="Read only" readOnly />
          <Input aria-label="Invalid input" aria-invalid defaultValue="Invalid value" />
        </Sample>
      </>
    ),
  },
  { name: 'Picker', alsoCovers: ['PickerPopup'], render: PickerExamples },
  { name: 'Pill', render: PillExamples },
  { name: 'InlineConfirm', render: ConfirmExamples },
  {
    name: 'FieldFrame',
    render: () => (
      <Sample state="Hint and error">
        <FieldFrame id="sample-field" label="Display name" hint="Visible to collaborators">
          <Input
            id="sample-field"
            aria-describedby="sample-field-hint"
            defaultValue="Sample name"
          />
        </FieldFrame>
        <CheckboxExample />
      </Sample>
    ),
  },
  { name: 'Form', alsoCovers: ['SearchInput'], render: FormExample },
  {
    name: 'FormField',
    render: () => (
      <>
        <Sample state="Valid and disabled">
          <FormField
            label="Project name"
            hint="Use a short name"
            revision={0}
            state={fieldState(0)}
          >
            {(binding) => <Input {...binding} defaultValue="Sample project" />}
          </FormField>
          <FormField label="Locked name" revision={0} state={fieldState(0)}>
            {(binding) => <Input {...binding} defaultValue="Locked" disabled />}
          </FormField>
        </Sample>
        <Sample state="Error">
          <FormField
            label="Repository name"
            revision={0}
            state={fieldState(0, 'Enter a repository name')}
          >
            {(binding) => <Input {...binding} required />}
          </FormField>
        </Sample>
      </>
    ),
  },
  { name: 'ActionButton', render: ActionExamples },
  { name: 'PressButton', render: PressButtonExample },
  { name: 'ShareRecipientSearch', render: RecipientExamples },
];
