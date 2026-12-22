// @vitest-environment jsdom
import { beforeEach, describe, expect, it, vi } from 'vitest';
import { flushPromises } from '@vue/test-utils';
import { createPinia, setActivePinia } from 'pinia';

const { api } = vi.hoisted(() => ({
  api: {
    comments: vi.fn(),
    posted: vi.fn(),
    files: vi.fn(),
    diff: vi.fn(),
    patchSets: vi.fn(),
    fetchPatchSet: vi.fn(),
    putView: vi.fn(),
  },
}));
vi.mock('@/api/client', () => ({ serverGone: () => false, api }));

import { useReview } from '@/stores/review';

const entry = (path: string) => ({
  path,
  oldPath: null,
  status: 'modified',
  language: 'text',
  binary: false,
  added: 1,
  removed: 0,
});

beforeEach(() => {
  vi.resetAllMocks();
  api.comments.mockResolvedValue([]);
  api.posted.mockResolvedValue([]);
  api.files.mockResolvedValue([entry('a')]);
  api.diff.mockResolvedValue({ path: 'a' });
  api.patchSets.mockResolvedValue({ sets: [], gerrit: null });
  localStorage.clear();
  setActivePinia(createPinia());
});

describe('a version picked, or named by the address', () => {
  it('keeps parent 1 of a merge, when the URL names it', async () => {
    const review = useReview();
    review.changeKey = 'k';
    const merge = { key: 'k', commit: 'c', parents: ['p', 'q'], isMerge: true };
    review.series = { changes: [merge] } as never;
    await review.openPlace({ change: 'k', base: 'parent1' } as never);

    expect(review.against).toBe('parent1');
  });

  it('treats a URL with base parent1 as the parent, on a commit with one parent', async () => {
    const review = useReview();
    review.changeKey = 'k';
    review.series = { changes: [{ key: 'k', commit: 'c', parents: ['p'] }] } as never;
    await review.openPlace({ change: 'k', base: 'parent1' } as never);

    expect(review.against).toBeUndefined();
  });

  it('keeps the whitespace setting', async () => {
    const review = useReview();
    review.config = { ui: { layout: 'classic' }, diff: { ignoreWhitespace: 'all' } } as never;
    review.changeKey = 'k';
    await review.openPatchSet(2);

    expect(api.files).toHaveBeenCalledWith('k', 2, undefined, 'all');
    expect(api.diff).toHaveBeenCalledWith('k', 'a', 2, undefined, 'all');
  });
});

describe('a jump to a remark, with Ignore whitespace on', () => {
  /// The store on change `k`, whose list holds `a` alone.
  function reading() {
    const review = useReview();
    review.config = { ui: { layout: 'classic' }, diff: { ignoreWhitespace: 'all' } } as never;
    review.changeKey = 'k';
    review.files = [entry('a')] as never;
    review.patchSets = [
      { number: 1, commit: 'c1' },
      { number: 2, commit: 'c2' },
    ] as never;
    return review;
  }
  const on = (commit: string, file: string) => ({ commit, anchor: { file } }) as never;

  /// Hold the file list of a change until the test lets it go.
  function hold(key: string, paths: string[]) {
    let go = () => {};
    const held = new Promise<void>((done) => (go = done));
    const others = api.files.getMockImplementation()!;
    api.files.mockImplementation(async (asked: string, ...rest: unknown[]) => {
      if (asked !== key) {
        return others(asked, ...rest);
      }
      await held;
      return paths.map(entry);
    });
    return go;
  }

  it('says why the file does not open when the setting hides it', async () => {
    const review = reading();

    expect(await review.openRemark('k', on('c1', 'space'))).toBe(false);
    expect(review.patchSet).toBe(1);
    expect(review.error).toContain('space is not in the list of files');
  });

  it('names the file of the last jump', async () => {
    const review = reading();
    await review.openRemark('k', on('c1', 'space'));
    await review.openRemark('k', on('c1', 'other'));

    expect(review.error).toContain('other is not in the list of files');
  });

  it('waits for the files of a change that still loads', async () => {
    const review = reading();
    api.patchSets.mockResolvedValue({ sets: [{ number: 1, commit: 'd' }], gerrit: null });
    const go = hold('k2', ['a', 'b']);
    const opening = review.openChange('k2');
    const jump = review.openRemark('k2', on('d', 'b'));
    go();
    await opening;

    expect(await jump).toBe(true);
    expect(review.filePath).toBe('b');
    expect(review.error).toBeNull();
  });

  it.each(['comments', 'patchSets'] as const)(
    'opens the file on a double-click, while the %s of the version load',
    async (slow) => {
      const review = reading();
      // Only patch set 1 touches `b`.
      api.files.mockImplementation(async (_key: string, ps?: number) =>
        (ps === 1 ? ['b'] : ['a']).map(entry),
      );
      const sets = { sets: review.patchSets, gerrit: null };
      let go = () => {};
      const held = new Promise<void>((done) => (go = done));
      api[slow].mockImplementation(async () => {
        await held;
        return slow === 'comments' ? [] : sets;
      });
      if (slow === 'patchSets') {
        await review.openChange('k');
      }
      const first = review.openRemark('k', on('c1', 'b'));
      await flushPromises();
      const second = review.openRemark('k', on('c1', 'b'));
      go();

      expect(await Promise.all([first, second])).toEqual([true, true]);
      expect(review.filePath).toBe('b');
      expect(review.error).toBeNull();
    },
  );

  it('does not wait for a fetch from Gerrit that has nothing to do with it', async () => {
    const review = reading();
    api.fetchPatchSet.mockReturnValue(new Promise(() => {}));
    void review.fetchPatchSet(1);
    api.patchSets.mockResolvedValue({ sets: [{ number: 1, commit: 'd' }], gerrit: null });
    const go = hold('k2', ['a', 'b']);
    void review.openChange('k2');
    const jump = review.openRemark('k2', on('d', 'b'));
    go();

    expect(await jump).toBe(true);
    expect(review.filePath).toBe('b');
  });

  it('says nothing once the reader opens another change', async () => {
    const review = reading();
    const go = hold('k2', ['z']);
    const jump = review.openRemark('k2', on('d', 'b'));
    await review.openChange('k3');
    go();

    expect(await jump).toBe(false);
    expect(review.changeKey).toBe('k3');
    expect(review.filePath).toBe('a');
    expect(review.error).toBeNull();
  });
});
