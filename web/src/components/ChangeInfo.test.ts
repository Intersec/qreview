// @vitest-environment jsdom
//
// What the block of change info shows of the change on Gerrit.

import { mount } from '@vue/test-utils';
import { describe, expect, it } from 'vitest';
import ChangeInfo from './ChangeInfo.vue';
import type { ChangeSummary, GerritChange, PatchSet } from '@/api/types';

const GERRIT: GerritChange = {
  number: 12321,
  url: 'https://review.example.com/c/myproject/+/12321',
  project: 'myproject',
  branch: 'main',
  status: 'NEW',
  topic: 'net-retry',
  owner: 'Ada',
};

const CHANGE: ChangeSummary = {
  key: 'I1',
  changeId: 'I1',
  subject: 'net: retry the read',
  author: 'Ada',
  commit: 'a'.repeat(40),
  parents: ['b'.repeat(40)],
  patchSetCount: 1,
  commentCount: 0,
  reviewed: false,
  isMerge: false,
  worktree: false,
};

function sets(...posted: number[]): PatchSet[] {
  return posted.map((count, i) => ({
    number: i + 1,
    commit: `${i + 1}`.repeat(40),
    parent: null,
    origin: 'gerrit',
    createdAt: '',
    subject: '',
    available: true,
    posted: count,
  }));
}

describe('the change info', () => {
  it('shows what Gerrit knows of the change', () => {
    const text = mount(ChangeInfo, { props: { gerrit: GERRIT, sets: sets(0) } }).text();

    expect(text).toContain('12321');
    expect(text).toContain('Active');
    expect(text).toContain('Ada');
    expect(text).toContain('myproject | main');
    expect(text).toContain('net-retry');
  });

  it('counts the remarks of every version, and names where they are', () => {
    const text = mount(ChangeInfo, { props: { gerrit: GERRIT, sets: sets(2, 0, 1) } }).text();

    expect(text).toContain('3 comments on Gerrit, on Patchset 1, Patchset 3');
  });

  it('says that the remarks came over ssh, and what REST adds', () => {
    const wrapper = mount(ChangeInfo, { props: { gerrit: GERRIT, sets: sets(2) } });

    expect(wrapper.find('.ssh-note').text()).toContain('over ssh');
    expect(wrapper.find('.ssh-note').attributes('title')).toContain('gerrit.auth.command');
  });

  it('shows nothing for a change the server does not know', () => {
    expect(mount(ChangeInfo, { props: { gerrit: null, sets: [] } }).html()).not.toContain('dl');
  });
});

describe('the box of the change page', () => {
  it('shows the same as the line, under its title', () => {
    const text = mount(ChangeInfo, {
      props: { gerrit: GERRIT, sets: sets(2, 0, 1), change: CHANGE, boxed: true },
    }).text();

    expect(text).toContain('Change Info');
    expect(text).toContain('12321');
    expect(text).toContain('3 comments on Gerrit, on Patchset 1, Patchset 3');
    expect(text).toContain('aaaaaaaaaaaa');
  });

  it('says what the clone knows of a change the server does not know', () => {
    const text = mount(ChangeInfo, {
      props: { gerrit: null, sets: [], change: CHANGE, boxed: true },
    }).text();

    expect(text).toContain('not on the server');
    expect(text).toContain('Ada');
    expect(text).toContain('aaaaaaaaaaaa');
  });
});
