import manifest from 'virtual:cma-web-build-evidence';
import { Table } from '../ui/Table';

export interface WebBuildManifest {
  readonly identity: {
    readonly version: string;
    readonly revision: string;
  };
  readonly registryVersion: number;
  readonly promotionEligible: boolean;
  readonly settings: readonly {
    readonly key: string;
    readonly value: boolean;
    readonly defaultValue: boolean;
    readonly source: 'default' | 'build-input';
  }[];
}

const columns = [
  { header: 'Setting' },
  { header: 'Build value' },
  { header: 'Default' },
  { header: 'Source' },
] as const;

export function WebBuildEvidence() {
  if (import.meta.env.VITE_WEB_BUILD_CONFIGURATION_ENABLED !== 'true' || manifest === null)
    return null;

  return (
    <details>
      <summary>Web build configuration</summary>
      <dl>
        <dt>Build</dt>
        <dd>{manifest.identity.version}</dd>
        <dt>Revision</dt>
        <dd>{manifest.identity.revision || 'Unavailable'}</dd>
        <dt>Registry version</dt>
        <dd>{manifest.registryVersion}</dd>
        <dt>Promotion eligible</dt>
        <dd>{manifest.promotionEligible ? 'Yes' : 'No'}</dd>
      </dl>
      <p>Deployment scope unverified</p>
      <Table
        label="Web build values"
        columns={columns}
        placement="effective-config__table"
        empty="No build values were reported."
      >
        {manifest.settings.map((setting) => (
          <tr key={setting.key} role="row">
            <th scope="row" role="rowheader">
              {setting.key}
            </th>
            {[
              String(setting.value),
              String(setting.defaultValue),
              setting.source === 'default' ? 'Default' : 'Build input',
            ].map((value, index) => (
              <td key={columns[index + 1]!.header} role="cell">
                <span className="effective-config__field-label" aria-hidden="true">
                  {columns[index + 1]!.header}
                </span>
                <span>{value}</span>
              </td>
            ))}
          </tr>
        ))}
      </Table>
    </details>
  );
}
