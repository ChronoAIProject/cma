import type { IconProps } from '../props';
import { brandPaths } from './paths';

const serviceBrands: Partial<Record<string, keyof typeof brandPaths>> = {
  'api-airtable': 'airtable',
  'api-asana': 'asana',
  'api-bitbucket': 'bitbucket',
  'api-discord': 'discord',
  'api-discord-bot': 'discord',
  'api-dropbox': 'dropbox',
  'api-figma': 'figma',
  'api-github': 'github',
  'api-github-pat': 'github',
  'api-gitlab': 'gitlab',
  'api-google': 'google',
  'api-google-calendar': 'google',
  'api-google-cloud': 'google',
  'api-google-docs': 'google',
  'api-google-drive': 'googledrive',
  'api-google-gmail': 'gmail',
  'api-google-sheets': 'google',
  'api-google-slides': 'google',
  'api-google-workspace': 'google',
  'api-jira': 'jira',
  'api-linear': 'linear',
  'api-notion': 'notion',
  'api-sentry': 'sentry',
  'api-telegram-bot': 'telegram',
  'api-whatsapp-business': 'whatsapp',
  'api-zoom': 'zoom',
  'llm-anthropic': 'anthropic',
  'llm-google-ai': 'google',
};

function monogram(label?: string): string {
  const [first = '', second] = label?.normalize().match(/\p{L}[\p{L}\p{M}]*/gu) ?? [];
  const letters = second ? `${[...first][0]}${[...second][0]}` : first;
  return [...letters.toUpperCase()].slice(0, 2).join('') || 'UN';
}

export function ServiceBrandIcon({
  serviceId,
  label,
  size = 16,
  className,
}: IconProps & { readonly serviceId: string; readonly label?: string | undefined }) {
  const brand = Object.hasOwn(serviceBrands, serviceId) ? serviceBrands[serviceId] : undefined;
  return (
    <svg
      width={size}
      height={size}
      className={className}
      viewBox="0 0 24 24"
      fill="currentColor"
      aria-hidden="true"
      xmlns="http://www.w3.org/2000/svg"
    >
      {brand ? (
        <path d={brandPaths[brand]} />
      ) : (
        <>
          <rect x="1" y="1" width="22" height="22" rx="3" fill="none" stroke="currentColor" />
          <text x="12" y="16" textAnchor="middle" fontSize="11" fontWeight="600">
            {monogram(label)}
          </text>
        </>
      )}
    </svg>
  );
}

export const IconGithub16 = (props: IconProps) => (
  <ServiceBrandIcon {...props} serviceId="api-github" />
);
