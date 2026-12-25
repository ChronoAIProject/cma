/**
 * How long the page relies on something that it cannot see for itself. A longer time hides a loss
 * or trusts an old answer, a shorter one shows notices and sends requests that nobody needs.
 */

/**
 * An accepted stream can be silent because nothing happens in the conversation. If it stays open
 * for this long, it counts as connected. A loss is worth a notice after the same time, because the
 * server ends streams as a matter of routine and most of them are back within a second.
 */
export const SETTLED_MS = 2500;

/**
 * When the tab returns, the page asks who is signed in, then for its access, and only then the
 * first stream starts. It uses the answer about the account if that is not older than this, which
 * leaves time for a slow answer about the access. A stream that waits longer, because the server
 * has named a time, asks again who is signed in.
 */
export const RETURN_CHECK_MS = 5000;
