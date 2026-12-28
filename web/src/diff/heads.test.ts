import { describe, expect, it } from 'vitest';
import { heads } from './heads';
import type { Hunk, Row } from '@/api/types';

function hunk(...rows: [Row['kind'], string][]): Hunk {
  return {
    oldStart: 1,
    oldLines: 1,
    newStart: 1,
    newLines: 1,
    header: '',
    rows: rows.map(([kind, text]) => ({ kind, text, oldLine: 1, newLine: 1 })),
  };
}

function texts(hunks: Hunk[]): string[] {
  return heads(hunks).map((row) => row.text);
}

describe('heads', () => {
  it('skips the context above a change', () => {
    expect(texts([hunk(['context', 'a'], ['context', 'b'], ['add', 'C'])])).toEqual(['C']);
  });

  it('stops once on a removal and the addition that replaced it', () => {
    expect(texts([hunk(['remove', 'a'], ['add', 'A'], ['add', 'B'])])).toEqual(['a']);
  });

  it('stops on each change of a hunk that holds several', () => {
    const wide = hunk(['add', 'A'], ['context', 'b'], ['remove', 'c'], ['context', 'd']);
    expect(texts([wide])).toEqual(['A', 'c']);
  });

  it('stops on the changes of every hunk', () => {
    const one = hunk(['context', 'a'], ['add', 'B']);
    const two = hunk(['add', 'C'], ['context', 'd']);
    expect(texts([one, two])).toEqual(['B', 'C']);
  });

  it('finds nothing when no line changed', () => {
    expect(texts([hunk(['context', 'a'])])).toEqual([]);
  });
});
