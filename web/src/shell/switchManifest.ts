export type SwitchInput =
  | { readonly source: 'default'; readonly input: null }
  | {
      readonly source: 'process' | 'env-file';
      readonly input: boolean | 'invalid';
    };

export type BuildSwitch = SwitchInput & {
  readonly id: string;
  readonly key: string;
  readonly default: boolean;
  readonly effective: boolean;
};

export interface WebSwitchManifest {
  readonly schemaVersion: 1;
  readonly registryVersion: number;
  readonly build: { readonly version: string; readonly revision: string; readonly local: boolean };
  readonly promotionScope: 'local' | 'unverified';
  readonly switches: readonly BuildSwitch[];
  readonly digest: string;
}
