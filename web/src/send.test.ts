import { describe, expect, it } from 'vitest';
import { sendPath, splitHanded } from './send';
import type { Comment, GerritStatus } from '@/api/types';

const status = (rest: GerritStatus['rest'], fallback: boolean): GerritStatus => ({
  rest,
  reason: null,
  base: null,
  fallback,
});

describe('the way a Send goes', () => {
  it('takes REST with credentials, even when an agent listens', () => {
    expect(sendPath(status('ok', false), true)).toBe('rest');
    expect(sendPath(status('ok', false), false)).toBe('rest');
  });

  it('hands the remarks to an agent that listens, without credentials', () => {
    expect(sendPath(status('anonymous', true), true)).toBe('agent');
    expect(sendPath(status('refused', true), true)).toBe('agent');
  });

  it('sends nothing without credentials and without an agent', () => {
    expect(sendPath(status('anonymous', true), false)).toBe('none');
    expect(sendPath(status('off', false), true)).toBe('none');
    expect(sendPath(null, true)).toBe('none');
  });
});

describe('what a Send hands out', () => {
  const remark = (id: string) => ({ key: 'I1', comment: { id } as Comment });

  it('leaves out what the agent holds, and keeps it apart', () => {
    const { toSend, withAgent } = splitHanded([remark('a'), remark('b')], new Set(['b']));

    expect(toSend.map((r) => r.comment.id)).toEqual(['a']);
    expect(withAgent.map((r) => r.comment.id)).toEqual(['b']);
  });
});
