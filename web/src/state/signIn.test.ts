import { afterEach, beforeEach, expect, it, vi } from 'vitest';

const MARKER_KEY = 'cma.auth.sign-in';
const NOTICE_KEY = 'cma.auth.sign-out';
const UUID = '[0-9a-f]{8}(-[0-9a-f]{4}){3}-[0-9a-f]{12}';

async function loadModules() {
  vi.resetModules();
  const [signIn, recovery, persisted] = await Promise.all([
    import('./signIn'),
    import('./authRecovery'),
    import('./persisted'),
  ]);
  return { ...signIn, ...recovery, ...persisted };
}
type Page = Awaited<ReturnType<typeof loadModules>>;

function tabRecords(): Storage {
  const records = new Map<string, string>();
  return {
    get length() {
      return records.size;
    },
    key: (index) => [...records.keys()][index] ?? null,
    getItem: (key) => records.get(key) ?? null,
    setItem: (key, value) => void records.set(key, value),
    removeItem: (key) => void records.delete(key),
    clear: () => records.clear(),
  };
}

/** The tab under test. The browser reports to it what the other tabs save, but not its own changes. */
let watching: Tab;

/** Tabs share localStorage. Each has its own sessionStorage, and each page its own memory. */
class Tab {
  readonly records = tabRecords();
  private page!: Page;
  private loadedBy: NavigationTimingType = 'navigate';

  static async open(): Promise<Tab> {
    const tab = new Tab();
    await tab.load();
    return tab;
  }

  /** The tab shows a new page: after a sign-in, with Back or after a reload. */
  async load(loadedBy: NavigationTimingType = 'navigate') {
    this.page = await loadModules();
    this.loadedBy = loadedBy;
  }

  run<Result>(act: (page: Page) => Result): Result {
    const before = sharedRecords();
    vi.stubGlobal('sessionStorage', this.records);
    vi.stubGlobal('performance', { getEntriesByType: () => [{ type: this.loadedBy }] });
    try {
      return act(this.page);
    } finally {
      vi.unstubAllGlobals();
      const after = sharedRecords();
      if (this !== watching)
        for (const key of [MARKER_KEY, NOTICE_KEY])
          if (before[key] !== after[key])
            window.dispatchEvent(new StorageEvent('storage', { key }));
    }
  }

  signIn = () => this.run((page) => page.currentSignIn());
  begin = () => this.run((page) => page.beginSignIn());
  confirm = () => this.run((page) => page.confirmSignIn());
  end = () => this.run((page) => page.endSignIn());
}

function sharedRecords(): Record<string, string | null> {
  try {
    return {
      [MARKER_KEY]: localStorage.getItem(MARKER_KEY),
      [NOTICE_KEY]: localStorage.getItem(NOTICE_KEY),
    };
  } catch {
    return {};
  }
}

let other: Tab;
let stop: (() => void) | undefined;

beforeEach(async () => {
  localStorage.clear();
  watching = await Tab.open();
  other = await Tab.open();
  watching.confirm();
  other.confirm();
});

afterEach(() => {
  stop?.();
  stop = undefined;
  vi.restoreAllMocks();
  localStorage.clear();
});

function listen() {
  const heard = vi.fn();
  stop = watching.run((page) => page.onSignInChange(heard));
  return heard;
}

function refuse(storage: Storage, ...methods: ('getItem' | 'setItem' | 'removeItem')[]) {
  for (const method of methods)
    vi.spyOn(storage, method).mockImplementation(() => {
      throw new DOMException('Storage is not available', 'SecurityError');
    });
}

it('stays the same while the person stays signed in, in every tab and after a reload', async () => {
  const heard = listen();
  const signIn = watching.signIn();
  watching.confirm();
  other.confirm();
  expect(other.signIn()).toBe(signIn);
  await watching.load('reload');
  watching.confirm();
  expect(watching.signIn()).toBe(signIn);
  expect(heard).not.toHaveBeenCalled();
});

it('holds only a random value', () => {
  expect(watching.signIn()).toMatch(new RegExp(`^${UUID}/$`));
  other.run((page) => page.publishSignOutNotice());
  expect(watching.signIn()).toMatch(new RegExp(`^${UUID}/${UUID}$`));
  other.begin();
  expect(other.records.getItem('cma.auth.sign-in-started')).toBe('1');
});

it('changes when another tab starts a sign-in, and again when that tab returns with an account', async () => {
  const heard = listen();
  const old = watching.signIn();
  other.begin();
  const during = watching.signIn();
  expect(during).not.toBe(old);
  expect(heard).toHaveBeenCalledTimes(1);

  // This tab is confirmed under the old account and sends a message.
  watching.confirm();
  expect(watching.signIn()).toBe(during);

  await other.load();
  other.confirm();
  const next = watching.signIn();
  expect([old, during]).not.toContain(next);
  expect(heard).toHaveBeenCalledTimes(2);

  // From here on everything belongs to the new sign-in.
  other.confirm();
  watching.confirm();
  await other.load('reload');
  other.confirm();
  expect(watching.signIn()).toBe(next);
  expect(heard).toHaveBeenCalledTimes(2);
});

it.each(['the page it left', 'a new page'])(
  'does not take Back to %s for the end of a sign-in, and still notices when Forward ends it',
  async (shown) => {
    other.begin();
    const during = watching.signIn();
    if (shown === 'a new page') await other.load('back_forward');
    other.confirm();
    expect(watching.signIn()).toBe(during);

    await other.load();
    other.confirm();
    expect(watching.signIn()).not.toBe(during);
  },
);

it('forgets a sign-in that returns without an account', async () => {
  other.begin();
  await other.load();
  other.end();
  watching.confirm();
  const signIn = watching.signIn();
  other.confirm();
  expect(watching.signIn()).toBe(signIn);
});

it('waits for the account when the first answer after the return is missing', async () => {
  other.begin();
  await other.load();
  // CMA does not answer, and the person loads the page again.
  await other.load('reload');
  const during = watching.signIn();
  other.confirm();
  expect(watching.signIn()).not.toBe(during);
});

it('notices the return after the tab has been cleaned up for another account', async () => {
  other.begin();
  other.run((page) => page.clearPersistedOnOwnerChange(false));
  await other.load();
  const during = watching.signIn();
  other.confirm();
  expect(watching.signIn()).not.toBe(during);
});

it('follows a sign-in in a window that this tab has opened', async () => {
  const signIn = watching.signIn();
  watching.run((page) => page.beginSignIn({ sessionStorage: other.records } as unknown as Window));
  const during = watching.signIn();
  expect(during).not.toBe(signIn);
  await watching.load('reload');
  watching.confirm();
  expect(watching.signIn()).toBe(during);
  await other.load();
  other.confirm();
  expect(watching.signIn()).not.toBe(during);
});

it('changes once when CMA answers signed out, however often it says so', () => {
  const heard = listen();
  const signIn = watching.signIn();
  other.end();
  other.end();
  watching.end();
  other.end();
  expect(heard).toHaveBeenCalledTimes(1);
  expect(watching.signIn()).not.toBe(signIn);
});

it('changes when a tab with an older version signs out', () => {
  const heard = listen();
  const signIn = watching.signIn();
  // An older version writes the notice and does not know the marker.
  other.run((page) => page.publishSignOutNotice());
  expect(heard).toHaveBeenCalled();
  expect(watching.signIn()).not.toBe(signIn);
});

it('hears the other tabs while the browser refuses to share storage', async () => {
  refuse(localStorage, 'getItem', 'setItem', 'removeItem');
  const heard = listen();
  const signIn = watching.signIn();
  expect(watching.signIn()).toBe(signIn);

  other.begin();
  await vi.waitFor(() => expect(heard).toHaveBeenCalledTimes(1));
  const during = watching.signIn();
  expect(during).not.toBe(signIn);

  await other.load();
  other.confirm();
  await vi.waitFor(() => expect(heard).toHaveBeenCalledTimes(2));
  const next = watching.signIn();
  expect(next).not.toBe(during);
  expect(other.signIn()).toBe(next);

  other.run((page) => page.publishSignOutNotice());
  await vi.waitFor(() => expect(heard).toHaveBeenCalledTimes(3));
  expect(watching.signIn()).not.toBe(next);
});

it('hears the start of a sign-in while the browser refuses every storage', async () => {
  refuse(localStorage, 'getItem', 'setItem', 'removeItem');
  refuse(other.records, 'getItem', 'setItem', 'removeItem');
  const heard = listen();
  const signIn = watching.signIn();
  other.begin();
  await vi.waitFor(() => expect(heard).toHaveBeenCalledTimes(1));
  expect(watching.signIn()).not.toBe(signIn);
  await other.load();
  expect(() => other.confirm()).not.toThrow();
  expect(() => other.end()).not.toThrow();
});

it('counts a reload as another sign-in while the storage is full', async () => {
  localStorage.clear();
  vi.spyOn(localStorage, 'setItem').mockImplementation(() => {
    throw new DOMException('Full', 'QuotaExceededError');
  });
  const signIn = watching.signIn();
  expect(watching.signIn()).toBe(signIn);
  await watching.load('reload');
  expect(watching.signIn()).not.toBe(signIn);
});

it('returns to the shared value when the browser saves again', () => {
  localStorage.clear();
  const full = vi.spyOn(localStorage, 'setItem').mockImplementation(() => {
    throw new DOMException('Full', 'QuotaExceededError');
  });
  const heard = listen();
  watching.signIn();
  full.mockRestore();
  other.begin();
  expect(heard).toHaveBeenCalledTimes(1);
  expect(watching.signIn()).toBe(other.signIn());
});

it('tells every listener until it stops, and nothing about other records', () => {
  const first = vi.fn();
  const second = vi.fn();
  const stopFirst = watching.run((page) => page.onSignInChange(first));
  const stopSecond = watching.run((page) => page.onSignInChange(second));
  window.dispatchEvent(new StorageEvent('storage', { key: 'cma:appearance' }));
  expect(first).not.toHaveBeenCalled();
  other.begin();
  stopFirst();
  other.begin();
  stopSecond();
  other.begin();
  expect(first).toHaveBeenCalledTimes(1);
  expect(second).toHaveBeenCalledTimes(2);
});
