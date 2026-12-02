import { describe, expect, it } from 'vitest';
import type { PatchSet, PostedComment } from '@/api/types';
import { remarkCount, sshNote, threadsByFile } from './remarks';

function set(posted: number, unresolved?: number): PatchSet {
  return {
    number: 1,
    commit: '1'.repeat(40),
    parent: null,
    origin: 'gerrit',
    createdAt: '',
    subject: '',
    available: true,
    posted,
    ...(unresolved === undefined ? {} : { unresolved }),
  };
}

describe('the count of Gerrit threads', () => {
  it('splits the threads by state, as Gerrit does', () => {
    expect(remarkCount([set(4, 1), set(2, 1)])).toBe('2 unresolved, 4 resolved');
  });

  it('leaves out a state that no thread has', () => {
    expect(remarkCount([set(2, 2)])).toBe('2 unresolved');
    expect(remarkCount([set(3, 0)])).toBe('3 resolved');
  });

  it('counts comments over ssh, which gives no state', () => {
    expect(remarkCount([set(1)])).toBe('1 comment');
    expect(remarkCount([set(2), set(1)])).toBe('3 comments');
  });

  it('says nothing when there is nothing', () => {
    expect(remarkCount([set(0)])).toBeNull();
  });
});

describe('the threads of each file', () => {
  function remark(id: string, file: string, thread: string): PostedComment {
    return {
      id,
      patchSet: 1,
      author: 'Jane',
      body: '',
      file,
      line: 1,
      thread,
      inReplyTo: thread === id ? null : thread,
      unresolved: true,
      updated: null,
    };
  }

  it('counts a thread once, its replies included', () => {
    const counts = threadsByFile([
      remark('a', 'net.c', 'a'),
      remark('b', 'net.c', 'a'),
      remark('c', 'net.c', 'c'),
      remark('d', 'ws.c', 'd'),
    ]);

    expect(counts.get('net.c')).toBe(2);
    expect(counts.get('ws.c')).toBe(1);
  });
});

describe('the note on ssh', () => {
  it('says what REST would add when only ssh answered', () => {
    expect(sshNote([set(2)])).toContain('gerrit.auth.command');
  });

  it('says nothing over REST, or with no remark', () => {
    expect(sshNote([set(2, 1)])).toBeNull();
    expect(sshNote([set(0)])).toBeNull();
  });
});
