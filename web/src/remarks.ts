// How the page counts the threads of Gerrit, the way Gerrit words them.

import type { PatchSet, PostedComment } from '@/api/types';

/// The threads of these versions together: "2 unresolved, 1 resolved", or
/// "3 comments" over ssh, which gives no state. Null when there are none.
export function remarkCount(sets: readonly PatchSet[]): string | null {
  const posted = sets.reduce((sum, set) => sum + (set.posted ?? 0), 0);
  if (posted === 0) {
    return null;
  }
  if (!sets.some((set) => set.unresolved !== undefined)) {
    return `${posted} ${posted === 1 ? 'comment' : 'comments'}`;
  }
  const unresolved = sets.reduce((sum, set) => sum + (set.unresolved ?? 0), 0);
  const resolved = posted - unresolved;
  const parts = [];
  if (unresolved > 0) {
    parts.push(`${unresolved} unresolved`);
  }
  if (resolved > 0) {
    parts.push(`${resolved} resolved`);
  }
  return parts.join(', ');
}

/// How many threads of Gerrit sit in each file, as Gerrit counts them: a
/// reply is part of its thread, not one more.
export function threadsByFile(remarks: readonly PostedComment[]): Map<string, number> {
  const seen = new Map<string, Set<string>>();
  for (const remark of remarks) {
    const threads = seen.get(remark.file) ?? new Set<string>();
    threads.add(remark.thread);
    seen.set(remark.file, threads);
  }
  return new Map([...seen].map(([file, threads]) => [file, threads.size]));
}

/// What ssh does not give, said where the reader sees the remarks. Null when
/// REST answered, or when there is no remark.
export function sshNote(sets: readonly PatchSet[]): string | null {
  const posted = sets.some((set) => (set.posted ?? 0) > 0);
  const rest = sets.some((set) => set.unresolved !== undefined);
  if (!posted || rest) {
    return null;
  }
  return (
    'Read over ssh, which gives no side, range or state: each remark stands on the new side, ' +
    'and no thread is carried to a newer patch set. Set gerrit.auth.command to read them over REST.'
  );
}
