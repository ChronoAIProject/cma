import { SectionNavigation } from '../ui/SectionNavigation';
import styles from './catalogue.module.css';
import { useId, useState } from 'react';
import { ComboBox, type ComboBoxOption } from '../ui/ComboBox';
import { CommandListBox } from '../ui/CommandListBox';
import { Tab, TabList, TabPanel, Tabs } from '../ui/Tabs';
import { Tree, TreeGroup } from '../ui/Tree';
import { useTreeCollection } from '../ui/treeCollectionContext';
import { Sample, type Example } from './example';

const reviewers: readonly ComboBoxOption[] = [
  { id: 'alex', text: 'Alex', content: 'Alex' },
  { id: 'sam', text: 'Sam', content: 'Sam (unavailable)', disabled: true },
];

function ReviewerExample() {
  const [query, setQuery] = useState('');
  const [open, setOpen] = useState(false);
  const options = reviewers.filter(({ text }) => text.toLowerCase().includes(query.toLowerCase()));

  return (
    <Sample state="Search, select, and show unavailable reviewers">
      <ComboBox
        label="Find a reviewer"
        listLabel="Reviewers"
        query={query}
        open={open}
        options={options}
        className=""
        inputClassName={styles['catalogue-search']!}
        placeholder="Find a reviewer"
        listClassName={styles['catalogue-options']!}
        field={(input) => input}
        onQueryChange={(value) => {
          setQuery(value);
          setOpen(true);
        }}
        onDismiss={() => setOpen(false)}
        onChoose={(id) => {
          const reviewer = reviewers.find((option) => option.id === id);
          if (reviewer) setQuery(reviewer.text);
          setOpen(false);
        }}
        empty={open && options.length === 0 ? 'No reviewers match' : undefined}
      />
    </Sample>
  );
}

const commands = [
  { key: 'preview', text: '/preview', content: '/preview' },
  { key: 'review', text: '/review', content: '/review' },
];

function CommandExample() {
  const id = useId();
  const [activeIndex, setActiveIndex] = useState(0);
  return (
    <Sample state="Command suggestions">
      <CommandListBox
        id={id}
        label="Sample commands"
        listRef={(list) => {
          // The catalogue list is inline and needs no anchored positioning.
          if (list) list.style.visibility = 'visible';
        }}
        options={commands}
        activeIndex={activeIndex}
        onChoose={setActiveIndex}
        className={styles['catalogue-options']!}
        optionClassName=""
        exiting={false}
        empty={null}
      />
    </Sample>
  );
}

function TabsExample({ activation }: { readonly activation: 'automatic' | 'manual' }) {
  const [selected, setSelected] = useState('overview');
  return (
    <Sample state={activation === 'manual' ? 'Manual activation' : 'Automatic activation'}>
      <Tabs selected={selected} onSelect={setSelected} activation={activation}>
        <TabList className={styles['catalogue-tabs']!} label="Workspace views">
          <Tab id="overview">Overview</Tab>
          <Tab id="activity">Activity</Tab>
          <Tab id="settings" isDisabled>
            Settings
          </Tab>
        </TabList>
        <TabPanel id="overview">Workspace overview</TabPanel>
        <TabPanel id="activity">Recent workspace activity</TabPanel>
      </Tabs>
    </Sample>
  );
}

function SampleTreeItem({ label }: { readonly label: string }) {
  const collection = useTreeCollection();
  if (!collection) throw new Error('SampleTreeItem requires Tree');
  return (
    <collection.TreeItem
      nodeId={label}
      label={label}
      row={{ 'aria-label': label, children: label }}
      rowRef={null}
    />
  );
}

function TreeExample({ grouped = false }: { readonly grouped?: boolean }) {
  const items = (
    <>
      <SampleTreeItem label="Draft" />
      <SampleTreeItem label="Review" />
    </>
  );
  return (
    <Sample state={grouped ? 'Grouped items' : 'Keyboard navigation'}>
      <Tree aria-label="Documents" className={styles['catalogue-options']!}>
        {grouped ? <TreeGroup label="Workspace">{items}</TreeGroup> : items}
      </Tree>
    </Sample>
  );
}

function SectionNavigationExample() {
  const [current, setCurrent] = useState('#Overview');
  return (
    <Sample state="Current section">
      <SectionNavigation
        label="Plan sections"
        items={[
          { id: '#Overview', label: 'Overview', href: '#Overview' },
          { id: '#Details', label: 'Details', href: '#Details' },
        ]}
        current={current}
        onNavigate={setCurrent}
      />
    </Sample>
  );
}

export const collectionExamples: readonly Example[] = [
  { name: 'SectionNavigation', render: SectionNavigationExample },
  { name: 'ComboBox', render: ReviewerExample },
  { name: 'CommandListBox', render: CommandExample },
  { name: 'Tabs', render: () => <TabsExample activation="automatic" /> },
  { name: 'TabList', render: () => <TabsExample activation="manual" /> },
  { name: 'TabPanel', render: () => <TabsExample activation="automatic" /> },
  { name: 'Tree', render: () => <TreeExample /> },
  { name: 'TreeGroup', render: () => <TreeExample grouped /> },
];
