/** What `live.ts` holds, apart from it so that a test can begin with nothing. */
export const held = new Map<string, unknown>();
/** Drops everything held, as another instance is shown. */
export const forgetLive = () => held.clear();
