// Which way a Send goes. See section 6.10 of the design.

import type { Comment, GerritStatus } from '@/api/types';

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

type Remark = { key: string; comment: Comment };

/// The staged remarks that a Send would hand out, and those that the agent
/// holds and has not reported. Handing one again may make a second draft,
/// so a Send leaves them out, and only the reader asks again.
export function splitHanded(
  staged: Remark[],
  handed: Set<string>,
): { toSend: Remark[]; withAgent: Remark[] } {
  return {
    toSend: staged.filter((r) => !handed.has(r.comment.id)),
    withAgent: staged.filter((r) => handed.has(r.comment.id)),
  };
}
