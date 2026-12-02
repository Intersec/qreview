import { describe, expect, it } from 'vitest';
import type { FileEntry } from '@/api/types';
import { modeChange } from './modes';

function entry(over: Partial<FileEntry> = {}): FileEntry {
  return {
    path: 'run.sh',
    oldPath: null,
    status: 'modified',
    language: '',
    binary: false,
    added: 0,
    removed: 0,
    ...over,
  };
}

describe('the change of mode', () => {
  it('names both modes, and what the new one means', () => {
    expect(modeChange(entry({ oldMode: '100644', newMode: '100755' }))).toBe(
      'Mode changed from 100644 to 100755 (executable)',
    );
    expect(modeChange(entry({ oldMode: '100755', newMode: '100644' }))).toBe(
      'Mode changed from 100755 to 100644',
    );
  });

  it('says nothing when the mode stays', () => {
    expect(modeChange(entry())).toBeNull();
  });
});
