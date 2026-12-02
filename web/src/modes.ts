// The change of mode of a file, in the words of Gerrit.

import type { FileEntry } from '@/api/types';

const NAMES: Record<string, string> = {
  '100755': 'executable',
  '120000': 'symlink',
  '160000': 'gitlink',
};

/// "Mode changed from 100644 to 100755 (executable)", or null when the
/// change keeps the mode.
export function modeChange(entry: FileEntry): string | null {
  if (!entry.oldMode || !entry.newMode) {
    return null;
  }
  const name = NAMES[entry.newMode];
  return `Mode changed from ${entry.oldMode} to ${entry.newMode}${name ? ` (${name})` : ''}`;
}
