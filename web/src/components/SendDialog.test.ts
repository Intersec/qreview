// @vitest-environment jsdom
//
// The dialog of Send sends on Enter or its button, and only when Gerrit
// takes a draft from this run. It names each remark, and why one did not
// leave.

import { mount } from '@vue/test-utils';
import { afterEach, describe, expect, it } from 'vitest';
import SendDialog from './SendDialog.vue';
import type { Comment, GerritStatus } from '@/api/types';

function staged(id: string): { key: string; comment: Comment } {
  return {
    key: 'I1',
    comment: {
      id,
      patchSet: 1,
      commit: 'abc',
      createdAt: '',
      updatedAt: '',
      scope: 'line',
      body: `Remark ${id}\nmore`,
      anchor: {
        file: 'a.c',
        side: 'new',
        startLine: 3,
        endLine: 3,
        startChar: null,
        endChar: null,
        blob: null,
        lineHash: null,
        context: [],
      },
      author: 'reader',
      parent: null,
      done: false,
      blocked: false,
      gerrit: { state: 'staged', patchSet: 2, resolve: false, id: null, sentAt: null },
    },
  };
}

const ok: GerritStatus = { rest: 'ok', reason: null, base: 'https://review.example.com' };

function dialog(
  status: GerritStatus | null,
  failed = new Map<string, string>(),
  unpushed: string[] = [],
  agent = false,
  handed = new Set<string>(),
  again = false,
) {
  return mount(SendDialog, {
    props: {
      series: false,
      staged: [staged('a')],
      status,
      failed,
      sending: false,
      subjectOf: (key: string) => (key === 'I1' ? 'net: retry' : undefined),
      unpushed,
      agent,
      handed,
      again,
    },
    attachTo: document.body,
  });
}

function press(key: string) {
  window.dispatchEvent(new KeyboardEvent('keydown', { key, cancelable: true }));
}

let wrapper: ReturnType<typeof dialog> | null = null;
afterEach(() => wrapper?.unmount());

describe('the dialog of Send', () => {
  it('lists each remark with its place and its patch set, and sends on Enter', () => {
    wrapper = dialog(ok);
    expect(wrapper.text()).toContain('a.c:3');
    expect(wrapper.text()).toContain('patch set 2');
    expect(wrapper.text()).toContain('Remark a');

    press('Enter');
    expect(wrapper.emitted('send')).toHaveLength(1);
  });

  it('sends nothing without the password, and says why', () => {
    wrapper = dialog({
      rest: 'anonymous',
      reason: 'No gerrit.auth.command in the configuration of the user',
      base: 'https://review.example.com',
    });

    press('Enter');
    expect(wrapper.emitted('send')).toBeUndefined();
    expect(wrapper.text()).toContain('gerrit.auth.command');
  });

  it('says why Gerrit refused a remark', () => {
    wrapper = dialog(ok, new Map([['a', 'Gerrit answered 400']]));
    expect(wrapper.get('[role=alert]').text()).toBe('Gerrit answered 400');
  });

  it('says to push first when Gerrit lacks the newest version, and still sends', () => {
    wrapper = dialog(ok, new Map(), ['I1']);
    expect(wrapper.text()).toContain('Gerrit does not hold the newest version of net: retry');
    expect(wrapper.text()).toContain('sends anyway');

    press('Enter');
    expect(wrapper.emitted('send')).toHaveLength(1);
  });

  it('says that REST sends, under the account of the reader', () => {
    wrapper = dialog(ok, new Map(), [], true);
    expect(wrapper.get('.send-path').text()).toContain('REST API of Gerrit');
  });

  it('hands the remarks to the agent that listens, without credentials', () => {
    const anonymous: GerritStatus = {
      rest: 'anonymous',
      reason: 'No gerrit.auth.command in the configuration of the user',
      base: null,
      fallback: true,
    };
    wrapper = dialog(anonymous, new Map(), [], true, new Set(['a']));
    expect(wrapper.get('.send-path').text()).toContain('the agent creates the drafts');
    expect(wrapper.text()).toContain('with the agent');
    expect(wrapper.text()).not.toContain('gerrit.auth.command');

    press('Enter');
    expect(wrapper.emitted('send')).toHaveLength(1);
  });

  it('warns before it hands the remarks of the agent again', () => {
    const anonymous: GerritStatus = { rest: 'anonymous', reason: null, base: null, fallback: true };
    wrapper = dialog(anonymous, new Map(), [], true, new Set(['a']), true);
    expect(wrapper.get('.panel-title').text()).toBe('The agent is sending');
    expect(wrapper.text()).toContain('a second draft');
    expect(wrapper.find('.send-path').exists()).toBe(false);

    press('Enter');
    expect(wrapper.emitted('send')).toHaveLength(1);
  });

  it('says when the agent that holds the remarks left', () => {
    const anonymous: GerritStatus = { rest: 'anonymous', reason: null, base: null, fallback: true };
    wrapper = dialog(anonymous, new Map(), [], false, new Set(['a']), true);
    expect(wrapper.get('.panel-title').text()).toBe('Held by the agent');
    expect(wrapper.text()).toContain('The agent left before it reported 1 remark');
  });

  it('says that the agent holds what an empty Send would send', () => {
    wrapper = mount(SendDialog, {
      props: {
        series: true,
        staged: [],
        status: ok,
        failed: new Map(),
        sending: false,
        subjectOf: () => undefined,
        held: 3,
      },
      attachTo: document.body,
    });
    expect(wrapper.text()).toContain('The agent holds the 3 remarks of the series for Gerrit.');
  });

  it('keeps the reason when no agent listens', () => {
    wrapper = dialog(
      { rest: 'anonymous', reason: 'No gerrit.auth.command', base: null, fallback: true },
      new Map(),
      [],
      false,
    );
    expect(wrapper.find('.send-path').exists()).toBe(false);
    expect(wrapper.text()).toContain('No gerrit.auth.command');
    press('Enter');
    expect(wrapper.emitted('send')).toBeUndefined();
  });

  it('closes on Escape', () => {
    wrapper = dialog(ok);
    press('Escape');
    expect(wrapper.emitted('close')).toHaveLength(1);
  });

  // A phone has no Enter to press.
  it('sends and closes with its buttons too', async () => {
    wrapper = dialog(ok);
    await wrapper.get('button:first-of-type').trigger('click');
    expect(wrapper.emitted('send')).toHaveLength(1);

    const cancel = wrapper.findAll('button').find((b) => b.text() === 'Cancel');
    await cancel!.trigger('click');
    expect(wrapper.emitted('close')).toHaveLength(1);
  });

  it('has no Send button without the password', () => {
    wrapper = dialog({ rest: 'anonymous', reason: 'No password', base: null });
    expect(wrapper.findAll('button').map((b) => b.text())).toEqual(['Close']);
  });
});
