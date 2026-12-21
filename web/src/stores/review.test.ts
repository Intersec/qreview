// @vitest-environment jsdom
import { beforeEach, describe, expect, it, vi } from 'vitest';
import { createPinia, setActivePinia } from 'pinia';

const { api } = vi.hoisted(() => ({
  api: {
    comments: vi.fn(),
    posted: vi.fn(),
    files: vi.fn(),
    diff: vi.fn(),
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
});
