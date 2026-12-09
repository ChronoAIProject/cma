import type { ReactNode } from 'react';
import { Tab, TabList, TabPanel, Tabs } from '../ui/Tabs';
import type { ProfileKind } from '../routing/routes';

export const PROFILE_KINDS: readonly { readonly kind: ProfileKind; readonly label: string }[] = [
  { kind: 'sandbox', label: 'Sandbox' },
  { kind: 'workspace', label: 'Workspace' },
  { kind: 'agent', label: 'Agent' },
];

export function ProfileTabs({
  kind,
  onChange,
  loading,
  children,
}: {
  readonly kind: ProfileKind;
  readonly onChange: (kind: ProfileKind) => void;
  readonly loading: boolean;
  readonly children: ReactNode;
}) {
  return (
    <Tabs selected={kind} onSelect={onChange}>
      <TabList className="profile-tabs" label="Profile kind">
        {PROFILE_KINDS.map((entry) => (
          <Tab key={entry.kind} id={entry.kind}>
            {entry.label}
          </Tab>
        ))}
      </TabList>
      <TabPanel id={kind} busy={loading}>
        {children}
      </TabPanel>
    </Tabs>
  );
}
