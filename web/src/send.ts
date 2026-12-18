// Which way a Send goes. See section 6.10 of the design.

import type { GerritStatus } from '@/api/types';

/// `rest`: over the REST API of Gerrit, with the authorization of the
/// reader. `agent`: handed to the agent, which creates the drafts with its
/// own tools for Gerrit. `none`: nothing sends.
export type SendPath = 'rest' | 'agent' | 'none';

/// Credentials that work always win. Without them, an agent that listens
/// sends.
export function sendPath(status: GerritStatus | null, agent: boolean): SendPath {
  if (status?.rest === 'ok') {
    return 'rest';
  }
  return status?.fallback && agent ? 'agent' : 'none';
}
