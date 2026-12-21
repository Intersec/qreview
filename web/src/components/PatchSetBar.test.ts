// @vitest-environment jsdom
//
// What the patch set bar says about the Gerrit remarks of each version.

import { flushPromises, mount } from '@vue/test-utils';
import { afterEach, describe, expect, it, vi } from 'vitest';
import { nextTick } from 'vue';
import PatchSetBar from './PatchSetBar.vue';
import type { GerritChange, PatchSet } from '@/api/types';

const GERRIT: GerritChange = {
  number: 12321,
  url: 'https://review.example.com/c/myproject/+/12321',
  project: 'myproject',
  branch: 'main',
  status: 'NEW',
  topic: '',
  owner: 'Ada',
};

function set(number: number, over: Partial<PatchSet> = {}): PatchSet {
  return {
    number,
    commit: `${number}`.repeat(40),
    parent: 'p'.repeat(40),
    origin: 'gerrit',
    createdAt: '2026-11-17T16:23:10Z',
    subject: '',
    gerritRef: `refs/changes/21/12321/${number}`,
    available: true,
    posted: 0,
    ...over,
  };
}

/// Patch set 1 on the server with three remarks, and the local commit.
function bar(against?: string, current?: number, first: Partial<PatchSet> = { posted: 3 }) {
  const sets = [set(1, first), set(2, { origin: 'local', gerritRef: undefined })];
  return mount(PatchSetBar, { props: { sets, current, against, gerrit: GERRIT, parents: [] } });
}

describe('the names of the versions', () => {
  it('calls a version of the server a Patchset, with its remarks', () => {
    const options = bar().findAll('#read-set option');

    expect(options[0].text()).toContain('Patchset 1');
    expect(options[0].text()).toContain('3 comments');
    expect(options[1].text()).toContain('Local');
    expect(options[1].text()).not.toContain('comment');
  });
});

describe('the remarks of another version', () => {
  it('says where they are when the version on the screen has none', () => {
    const wrapper = bar();

    expect(wrapper.find('.elsewhere').text()).toContain('Gerrit holds 3 comments on Patchset 1');
    wrapper.find('.elsewhere button').trigger('click');
    expect(wrapper.emitted('open')).toEqual([[2, 'ps:1']]);
  });

  it('names only the resolved threads, because the others are carried here', () => {
    const wrapper = bar(undefined, undefined, { posted: 3, unresolved: 1 });

    expect(wrapper.find('.elsewhere').text()).toContain('Gerrit holds 2 resolved on Patchset 1');
  });

  it('says nothing when every thread there waits, and is carried here', () => {
    const wrapper = bar(undefined, undefined, { posted: 2, unresolved: 2 });

    expect(wrapper.find('.elsewhere').exists()).toBe(false);
  });

  it('says nothing once that version is on the left', () => {
    expect(bar('ps:1').find('.elsewhere').exists()).toBe(false);
  });

  it('says nothing on the version that holds them', () => {
    expect(bar(undefined, 1).find('.elsewhere').exists()).toBe(false);
  });

  it('never offers a newer version, which would stand on the left', () => {
    const sets = [set(1), set(2, { posted: 2 })];
    const wrapper = mount(PatchSetBar, {
      props: { sets, current: 1, against: undefined, gerrit: GERRIT, parents: [] },
    });

    expect(wrapper.find('.elsewhere').exists()).toBe(false);
  });
});

describe('the versions that can be picked', () => {
  const read = (sets: PatchSet[], current: number, against?: string) =>
    mount(PatchSetBar, { props: { sets, current, against, gerrit: GERRIT, parents: [] } });
  const three = [set(1), set(2), set(3)];
  const offered = (wrapper: ReturnType<typeof read>, list: string) =>
    wrapper.findAll(`${list} option`).map((option) => option.attributes('value'));

  it('compares a version only against an older one', () => {
    // Patch set 2 read against patch set 1.
    const wrapper = read(three, 2, 'ps:1');

    // On the left, the versions older than the one on the right.
    expect(offered(wrapper, '#base-of')).toEqual(['parent', 'ps:1']);
    // On the right, the versions newer than the one on the left.
    expect(offered(wrapper, '#read-set')).toEqual(['2', '3']);
  });

  it('offers every version on the right when the base is the parent', () => {
    expect(offered(read(three, 2), '#read-set')).toEqual(['1', '2', '3']);
  });

  const local = { origin: 'local', gerritRef: undefined } as const;

  it('takes a version that is not pushed as the newest, even with an older date', () => {
    // An amend that is not pushed yet keeps the date of its author, earlier
    // than the upload of patch set 1.
    const sets = [
      set(1, { createdAt: '2026-01-01T10:00:00Z' }),
      set(2, { ...local, createdAt: '2026-01-01T09:00:00Z' }),
    ];

    expect(offered(read(sets, 2), '#base-of')).toEqual(['parent', 'ps:1']);
    expect(offered(read(sets, 2, 'ps:1'), '#read-set')).toEqual(['2']);
  });

  it('takes a version that is not pushed as the one before the commit under review', () => {
    // Patch set 2 is under review, and Gerrit already holds patch set 3.
    const sets = [set(1), set(4, local), set(3), set(2, { origin: 'local' })];

    expect(offered(read(sets, 4), '#base-of')).toEqual(['parent', 'ps:1']);
    expect(offered(read(sets, 2), '#base-of')).toEqual(['parent', 'ps:1', 'ps:4']);
    expect(offered(read(sets, 3), '#base-of')).toEqual(['parent', 'ps:1', 'ps:4', 'ps:2']);
  });

  it('offers a round that was never pushed as a base for the fix that was', () => {
    // The first round was reviewed here only. Its amend is patch set 1.
    const sets = [set(2, local), set(1, { origin: 'local' })];

    expect(offered(read(sets, 1), '#base-of')).toEqual(['parent', 'ps:2']);
    expect(offered(read(sets, 2), '#base-of')).toEqual(['parent']);
    expect(offered(read(sets, 1, 'ps:2'), '#read-set')).toEqual(['1']);
  });

  it('offers the local commit as a base for a newer patch set of Gerrit', () => {
    // The commit under review stands last in the list, but Gerrit already
    // holds patch set 3, uploaded after it.
    const sets = [set(1), set(3), set(2, { origin: 'local' })];

    expect(offered(read(sets, 3), '#base-of')).toEqual(['parent', 'ps:1', 'ps:2']);
    expect(offered(read(sets, 2), '#base-of')).toEqual(['parent', 'ps:1']);
    expect(offered(read(sets, 3, 'ps:2'), '#read-set')).toEqual(['3']);
  });

  it('keeps the order of the list between versions that Gerrit does not know', () => {
    const sets = [set(1, local), set(2, local), set(3, local)];

    expect(offered(read(sets, 2), '#base-of')).toEqual(['parent', 'ps:1']);
    expect(offered(read(sets, 3, 'ps:2'), '#read-set')).toEqual(['3']);
  });

  it('fetches a version picked on the left that is not in this clone', async () => {
    const wrapper = read([set(1, { available: false }), set(2)], 2);
    await wrapper.get('#base-of').setValue('ps:1');

    expect(wrapper.emitted('fetch')).toEqual([[1]]);
    expect(wrapper.emitted('open')).toBeUndefined();
  });

  it('goes back to the version that is read when it asks for a fetch', async () => {
    // The fetch can fail, and then no prop changes.
    const wrapper = read([set(1, { available: false }), set(2), set(3, { available: false })], 2);
    const base = wrapper.get<HTMLSelectElement>('#base-of');
    const target = wrapper.get<HTMLSelectElement>('#read-set');
    await base.setValue('ps:1');
    await target.setValue('3');

    expect(wrapper.emitted('fetch')).toEqual([[1], [3]]);
    expect(base.element.value).toBe('parent');
    expect(target.element.value).toBe('2');
  });

  it('still shows a URL that compares a version against a newer one', () => {
    // An address written before the rule: patch set 1 against patch set 3.
    const wrapper = read(three, 1, 'ps:3');

    expect((wrapper.find('#base-of').element as HTMLSelectElement).value).toBe('ps:3');
    expect((wrapper.find('#read-set').element as HTMLSelectElement).value).toBe('1');
  });
});

describe('the hash of the version on the right', () => {
  afterEach(() => {
    vi.useRealTimers();
  });

  it('shows the copy button again, not "Copied", after a switch to another version', async () => {
    Object.defineProperty(navigator, 'clipboard', {
      value: { writeText: vi.fn(async () => {}) },
      configurable: true,
    });
    const wrapper = bar(undefined, 2);
    await wrapper.get('button.copy-hash').trigger('click');
    await flushPromises();
    await wrapper.setProps({ current: 1 });

    expect(wrapper.get('button.copy-hash').attributes('aria-label')).toBe('Copy the commit hash');
  });

  it('copies nothing without a clipboard, and still shows the hash in its tooltip', async () => {
    Object.defineProperty(navigator, 'clipboard', { value: undefined, configurable: true });
    const wrapper = bar(undefined, 1);
    const button = wrapper.get('button.copy-hash');

    await button.trigger('click');
    await flushPromises();

    expect(button.attributes('aria-label')).toBe('Copy the commit hash');
    expect(button.attributes('title')).toBe(`Copy ${'1'.repeat(40)}`);
  });

  it('is copied by the button beside it, which says so for a moment', async () => {
    vi.useFakeTimers({ toFake: ['setTimeout', 'clearTimeout'] });
    const writeText = vi.fn(async () => {});
    Object.defineProperty(navigator, 'clipboard', { value: { writeText }, configurable: true });
    const wrapper = bar(undefined, 1);
    const button = wrapper.get('button.copy-hash');

    await button.trigger('click');
    await flushPromises();

    expect(writeText).toHaveBeenCalledWith('1'.repeat(40));
    expect(button.attributes('aria-label')).toBe('Copied');

    vi.advanceTimersByTime(1500);
    await nextTick();
    expect(button.attributes('aria-label')).toBe('Copy the commit hash');
  });
});

/// A change of one version, with nothing on Gerrit.
function one(always: boolean, parents: string[] = []) {
  const sets = [set(1)];
  return mount(PatchSetBar, {
    props: { sets, current: undefined, against: undefined, gerrit: null, parents, always },
  });
}

describe('a change with one version', () => {
  it('compares a root commit against the empty tree, not a parent', () => {
    expect(one(true).find('#base-of option').text()).toBe('Base | the empty tree');
  });

  it('shows the bar when asked, so the hash can be copied', () => {
    expect(one(true).find('button.copy-hash').exists()).toBe(true);
  });

  it('shows no bar otherwise: there is nothing to pick', () => {
    expect(one(false).find('.patch-bar').exists()).toBe(false);
  });
});

describe('the bases of a commit', () => {
  const bases = (parents: string[]) =>
    one(true, parents)
      .findAll('#base-of option')
      .map((option) => option.attributes('value'));

  it('offers its parent only once when it has one parent, not again as parent 1', () => {
    expect(bases(['a'.repeat(40)])).toEqual(['parent']);
  });

  it('offers each parent of a merge beside the auto-merge', () => {
    expect(bases(['a'.repeat(40), 'b'.repeat(40)])).toEqual(['parent', 'parent1', 'parent2']);
  });
});
