// @vitest-environment jsdom
//
// The bar above the diff: the change, and where the file stands in it.

import { mount } from '@vue/test-utils';
import { describe, expect, it } from 'vitest';
import ChangeBar from './ChangeBar.vue';
import type { ChangeSummary, FileEntry } from '@/api/types';

function file(path: string, binary = false): FileEntry {
  return { path, oldPath: null, status: 'modified', language: '', binary, added: 1, removed: 0 };
}

const CHANGE = { subject: 'work', author: 'Ada', commit: 'a'.repeat(40) } as ChangeSummary;

describe('the change bar', () => {
  it('counts every file, a binary one included, as Gerrit does', () => {
    const files = [file('/COMMIT_MSG'), file('img.png', true), file('a.c')];
    const text = mount(ChangeBar, {
      props: { change: CHANGE, files, filePath: 'a.c', gerrit: null },
    }).text();

    expect(text).toContain('File 3 of 3');
  });
});
