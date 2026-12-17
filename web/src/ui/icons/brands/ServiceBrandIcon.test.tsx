import { render } from '@testing-library/react';
import { expect, it } from 'vitest';
import { ServiceBrandIcon } from './ServiceBrandIcon';
import { brandPaths } from './paths';

const mapped = {
  airtable: ['api-airtable'],
  anthropic: ['llm-anthropic'],
  asana: ['api-asana'],
  bitbucket: ['api-bitbucket'],
  discord: ['api-discord', 'api-discord-bot'],
  dropbox: ['api-dropbox'],
  figma: ['api-figma'],
  github: ['api-github', 'api-github-pat'],
  gitlab: ['api-gitlab'],
  gmail: ['api-google-gmail'],
  google: [
    'api-google',
    'llm-google-ai',
    'api-google-calendar',
    'api-google-cloud',
    'api-google-docs',
    'api-google-sheets',
    'api-google-slides',
    'api-google-workspace',
  ],
  googledrive: ['api-google-drive'],
  jira: ['api-jira'],
  linear: ['api-linear'],
  notion: ['api-notion'],
  sentry: ['api-sentry'],
  telegram: ['api-telegram-bot'],
  whatsapp: ['api-whatsapp-business'],
  zoom: ['api-zoom'],
} satisfies Record<keyof typeof brandPaths, string[]>;

it.each(Object.entries(mapped))(
  'renders the audited %s path for its exact service IDs',
  (brand, ids) => {
    const { container } = render(
      ids.map((id) => <ServiceBrandIcon key={id} serviceId={id} label="Renamed service" />),
    );
    expect(container.querySelectorAll('svg')).toHaveLength(ids.length);
    for (const icon of container.querySelectorAll('svg')) {
      expect(icon).toHaveAttribute('fill', 'currentColor');
      expect(icon).toHaveAttribute('viewBox', '0 0 24 24');
      expect(icon).toHaveAttribute('width', '16');
      expect(icon).toHaveAttribute('height', '16');
      expect(icon).toHaveAttribute('aria-hidden', 'true');
      expect(icon.querySelector('path')).toHaveAttribute(
        'd',
        brandPaths[brand as keyof typeof brandPaths],
      );
    }
  },
);

it.each([
  ['api-slack', 'Slack', 'SL'],
  ['llm-openai', 'OpenAI', 'OP'],
  ['api-lark-bot', 'Lark', 'LA'],
  ['api-feishu', '飞书', '飞书'],
  ['api-trello', 'Trello', 'TR'],
  ['github', 'GitHub', 'GI'],
  ['API-GITHUB', 'GitHub', 'GI'],
  ['constructor', 'Cloud Storage', 'CS'],
  ['unknown', '  123 ! ', 'UN'],
  ['unknown', undefined, 'UN'],
] as const)('renders a square monogram for %s with label %s', (serviceId, label, initials) => {
  const { container } = render(<ServiceBrandIcon serviceId={serviceId} label={label} />);
  const icon = container.querySelector('svg');
  expect(icon).toHaveAttribute('aria-hidden', 'true');
  expect(icon?.querySelector('path')).toBeNull();
  expect(icon?.querySelector('rect')).toHaveAttribute('stroke', 'currentColor');
  expect(icon?.querySelector('text')?.textContent).toBe(initials);
});
