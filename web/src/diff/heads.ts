// Where the keyboard stops when it walks the changes of a file.

import type { Hunk, Row } from '@/api/types';

/// The first row of each run of changed lines.
///
/// The head of a hunk is not a stop: it is a line of context, and a wide
/// context puts several changes far apart in one hunk.
export function heads(hunks: Hunk[]): Row[] {
  return hunks.flatMap((hunk) =>
    hunk.rows.filter(
      (row, index) =>
        row.kind !== 'context' && (index === 0 || hunk.rows[index - 1].kind === 'context'),
    ),
  );
}
