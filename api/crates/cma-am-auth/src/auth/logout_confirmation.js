const button = document.getElementById('sign-out');
const status = document.getElementById('status');

button.addEventListener('click', async () => {
  button.disabled = true;
  status.textContent = 'Signing out…';
  try {
    const options = {
      credentials: 'same-origin',
      mode: 'same-origin',
      cache: 'no-store',
      redirect: 'manual',
      signal: AbortSignal.timeout(8000),
    };
    const response = await fetch('/auth/logout', {
      ...options,
      method: 'POST',
      headers: { 'X-CMA-Logout': '1' },
    });
    if (response.type !== 'opaqueredirect') throw new Error('Sign-out was refused');

    const session = await fetch('/auth/session', {
      ...options,
      method: 'GET',
      redirect: 'error',
      signal: AbortSignal.timeout(8000),
    });
    if (session.status !== 401) throw new Error('Sign-out was not confirmed');
    const identity = await session.json();
    if (identity.authenticated !== false || identity.silent_sign_in === true) {
      throw new Error('Sign-out was not confirmed');
    }

    const notice = crypto.randomUUID();
    try {
      // The Web shell consumes this before restoring any per-tab state.
      sessionStorage.setItem('cma.auth.confirmed-sign-out', '1');
    } catch {}
    try {
      sessionStorage.setItem('cma.auth.silent-attempt', '1');
    } catch {}
    try {
      localStorage.setItem('cma.auth.sign-out', notice);
    } catch {}
    try {
      const channel = new BroadcastChannel('cma.auth.sign-out');
      channel.postMessage(notice);
      channel.close();
    } catch {}
    window.location.assign('/');
  } catch {
    button.disabled = false;
    status.textContent = 'Sign-out did not complete. Try again.';
  }
});
