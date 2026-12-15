import { AsyncStatus } from '../ui/AsyncStatus';
import { useRef, useState } from 'react';
import { Tab, TabList, TabPanel, Tabs } from '../ui/Tabs';
import { Presence } from '../ui/Presence';
import type { TriggerEmbed } from '@cma/client';
import { Button } from '../ui/Button';
import { IconCopyOutline16 } from '../ui/icons';

const HOSTS = [
  {
    key: 'markdown',
    name: 'README or Markdown',
    guidance: 'Paste into the Markdown source of your README.',
  },
  { key: 'html', name: 'Web page', guidance: 'Paste into the HTML where the button belongs.' },
  {
    key: 'javascript',
    name: 'Page with JavaScript',
    guidance: 'Include the script once and place the custom element where the button belongs.',
  },
  { key: 'react', name: 'React app', guidance: 'Use this JSX inside your component.' },
  { key: 'url', name: 'Just the link', guidance: 'Use this URL as the destination of your link.' },
] as const;

export function CopyCode({ text, label }: { readonly text: string; readonly label: string }) {
  const [feedback, setFeedback] = useState('');
  const version = useRef(0);
  const copy = async () => {
    const current = ++version.current;
    try {
      await navigator.clipboard.writeText(text);
      if (current === version.current) setFeedback('Copied');
    } catch {
      if (current === version.current) setFeedback('Copy failed');
    }
  };
  return (
    <div className="trigger-code">
      <div className="trigger-code__header">
        <span>{label}</span>
        <Presence>
          {feedback === '' ? null : (
            <AsyncStatus as="span" live="polite" className="trigger-copy-feedback">
              {feedback}
            </AsyncStatus>
          )}
        </Presence>
        <Button
          variant="ghost"
          size="sm"
          icon={<IconCopyOutline16 />}
          aria-label={`Copy ${label}`}
          title={`Copy ${label}`}
          onClick={() => void copy()}
        />
      </div>
      <pre aria-label={label} tabIndex={0}>
        <code>{text}</code>
      </pre>
    </div>
  );
}

export function SnippetTabs({ descriptor }: { readonly descriptor: TriggerEmbed }) {
  const [selected, setSelected] = useState<(typeof HOSTS)[number]['key']>(HOSTS[0].key);
  const host = HOSTS.find((item) => item.key === selected) ?? HOSTS[0];
  return (
    <Tabs className="trigger-snippets" selected={selected} onSelect={setSelected}>
      <TabList className="trigger-tabs" label="Button host">
        {HOSTS.map((item) => (
          <Tab key={item.key} id={item.key}>
            {item.name}
          </Tab>
        ))}
      </TabList>
      <TabPanel id={host.key}>
        <CopyCode
          key={`${host.key}:${descriptor.public_url}`}
          text={descriptor.snippets[host.key]}
          label={`${host.name} snippet`}
        />
        <p className="trigger-caption">{host.guidance}</p>
        {host.key === 'javascript' ? (
          <div className="trigger-security">
            <CopyCode text={descriptor.javascript_sri} label="Subresource integrity" />
            <CopyCode
              text={descriptor.content_security_policy.img_src}
              label="Image CSP directive"
            />
            <CopyCode
              text={descriptor.content_security_policy.script_src}
              label="Script CSP directive"
            />
          </div>
        ) : null}
      </TabPanel>
    </Tabs>
  );
}
