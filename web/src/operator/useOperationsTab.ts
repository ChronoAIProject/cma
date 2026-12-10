import { useCallback, useEffect, useSyncExternalStore } from 'react';
import { needsNavigationConfirmation, requestNavigation } from '../routing/navigationGuard';
import { settingsSection, settingsSectionHref } from './settingsSections';

function subscribe(listener: () => void) {
  const onTraversal = () => {
    if (!needsNavigationConfirmation({ url: window.location.href, state: window.history.state }))
      listener();
  };
  window.addEventListener('popstate', onTraversal);
  window.addEventListener('hashchange', onTraversal);
  window.addEventListener('cma:navigate', listener);
  window.addEventListener('cma:operations-tab', listener);
  return () => {
    window.removeEventListener('popstate', onTraversal);
    window.removeEventListener('hashchange', onTraversal);
    window.removeEventListener('cma:navigate', listener);
    window.removeEventListener('cma:operations-tab', listener);
  };
}

function replaceLocation(url: string) {
  const state = window.history.state;
  window.history.replaceState(state, '', url);
  window.dispatchEvent(new Event('cma:operations-tab'));
}

export function openSettingsSection(url: string) {
  // The mounted app router owns indexed history and guarded Back/Forward.
  const event = new CustomEvent('cma:route-request', { detail: url, cancelable: true });
  if (!window.dispatchEvent(event)) return;
  const state = window.history.state;
  requestNavigation({ url, state }, () => {
    window.history.pushState(state, '', url);
    window.dispatchEvent(new Event('cma:operations-tab'));
  });
}

export function useOperationsTab() {
  const href = useSyncExternalStore(subscribe, () => window.location.href);
  const url = new URL(href);
  const raw = url.searchParams.get('tab');
  const oldSettings = raw === 'warm_pools' || raw === 'effective_config';
  const selected = oldSettings ? 'settings' : raw === 'usage' ? 'sandboxes' : (raw ?? 'sandboxes');
  const section = settingsSection(url);
  const setSelected = useCallback((value: string) => {
    const next = new URL(window.location.href);
    if (value === 'sandboxes') next.searchParams.delete('tab');
    else next.searchParams.set('tab', value);
    if (value !== 'settings') {
      next.searchParams.delete('section');
      if (next.hash.startsWith('#setting-')) next.hash = '';
    }
    const target = next.pathname + next.search + next.hash;
    requestNavigation({ url: target, state: window.history.state }, () => replaceLocation(target));
  }, []);
  useEffect(() => {
    if (window.location.href !== href) return;
    if (raw === 'usage') setSelected('sandboxes');
    if (oldSettings) replaceLocation(settingsSectionHref(section));
  }, [href, raw, oldSettings, section, setSelected]);
  return [selected, setSelected, section] as const;
}
