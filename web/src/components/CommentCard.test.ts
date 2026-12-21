// @vitest-environment jsdom
//
// A thread on its card: the replies under the remark, the Done box that
// folds it, and the mark of a thread that waits for the reader.

import { mount, type DOMWrapper } from '@vue/test-utils';
import { computed, nextTick, ref, type Ref } from 'vue';
import { describe, expect, it, vi } from 'vitest';
import CommentCard from './CommentCard.vue';
import { threadSlot, write } from '@/diff/drafts';
import { FOLD_DONE, THREADS, type FoldDone, type Threads } from '@/diff/threads';
import type { Anchor, Comment, Side } from '@/api/types';

function comment(id: string, extra: Partial<Comment> = {}): Comment {
  return {
    id,
    patchSet: 1,
    commit: 'abc',
    createdAt: `2026-10-03T10:0${id.length}:00Z`,
    updatedAt: '',
    scope: 'line',
    body: `Body of ${id}`,
    anchor: null,
    author: 'reader',
    parent: null,
    done: false,
    blocked: false,
    gerrit: null,
    ...extra,
  };
}

function card(
  remark: Comment,
  replies: Comment[] = [],
  attach = false,
  moved: Record<string, { id: string; commit: string }> = {},
  foldDone: Ref<FoldDone | null> = ref(null),
  answering: Ref<string | null> = ref(null),
  onGerrit: boolean | Side[] = false,
) {
  const sides: Side[] = onGerrit === true ? ['old', 'new'] : onGerrit === false ? [] : onGerrit;
  const threads: Threads = {
    setGerrit: vi.fn(async () => {}),
    gerritSides: computed(() => sides),
    repliesOf: () => replies,
    reply: vi.fn(async () => {}),
    ask: vi.fn(async () => {}),
    setDone: vi.fn(async () => {}),
    blockedChanges: computed(() => new Set<string>()),
    blockedFiles: computed(() => new Set<string>()),
    movedTo: (id: string) => moved[id],
    follow: vi.fn(async () => {}),
    answering: computed(() => answering.value),
  };
  const wrapper = mount(CommentCard, {
    props: { comment: remark, at: 'abc' },
    global: { provide: { [THREADS as symbol]: threads, [FOLD_DONE as symbol]: foldDone } },
    ...(attach ? { attachTo: document.body } : {}),
  });
  return { wrapper, threads };
}

describe('a thread', () => {
  it('shows its replies under the remark, each with its author', () => {
    const { wrapper } = card(comment('a'), [
      comment('bb', { parent: 'a', author: 'agent', body: 'An answer.' }),
    ]);

    const reply = wrapper.get('.talk-reply');
    expect(reply.text()).toContain('Agent');
    expect(reply.text()).toContain('An answer.');
    expect(reply.classes()).toContain('talk-reply-agent');
  });

  it('marks a remark of the agent', () => {
    const { wrapper } = card(comment('a', { author: 'agent' }));

    expect(wrapper.get('article').classes()).toContain('talk-agent');
  });

  it('folds when done, and one click unfolds it without a change of state', async () => {
    const { wrapper, threads } = card(comment('a', { done: true, body: 'Rename b.\nMore.' }));

    expect(wrapper.find('.prose-comment').exists()).toBe(false);
    expect(wrapper.get('.talk-summary').text()).toBe('Rename b.');

    await wrapper.get('.talk-fold').trigger('click');

    expect(wrapper.find('.prose-comment').exists()).toBe(true);
    expect(threads.setDone).not.toHaveBeenCalled();
  });

  it('unfolds and folds with the whole file, even after a click by hand', async () => {
    const foldDone = ref<FoldDone | null>(null);
    const { wrapper } = card(comment('a', { done: true }), [], false, {}, foldDone);
    const open = () => wrapper.find('.prose-comment').exists();

    foldDone.value = { folded: false };
    await nextTick();
    expect(open()).toBe(true);

    // The reader folds it again, then asks to unfold them all once more.
    await wrapper.get('.talk-fold').trigger('click');
    expect(open()).toBe(false);
    foldDone.value = { folded: false };
    await nextTick();
    expect(open()).toBe(true);

    foldDone.value = { folded: true };
    await nextTick();
    expect(open()).toBe(false);
  });

  it('comes unfolded on a line opened after the reader unfolded them all', () => {
    const { wrapper } = card(comment('a', { done: true }), [], false, {}, ref({ folded: false }));

    expect(wrapper.find('.prose-comment').exists()).toBe(true);
  });

  it('checks the Done box through the threads', async () => {
    const { wrapper, threads } = card(comment('a'));
    const box = wrapper.get('input[type="checkbox"]');

    (box.element as HTMLInputElement).checked = true;
    await box.trigger('change');

    expect(threads.setDone).toHaveBeenCalledWith('a', true);
  });

  it('never folds a thread that waits for the reader, and says so', () => {
    const { wrapper } = card(comment('a', { done: true }), [
      comment('bb', { parent: 'a', author: 'agent', blocked: true }),
    ]);

    expect(wrapper.get('article').classes()).toContain('talk-blocked');
    expect(wrapper.text()).toContain('waits for you');
    expect(wrapper.find('.prose-comment').exists()).toBe(true);
  });

  it('sends a reply', async () => {
    const { wrapper, threads } = card(comment('a'));

    const reply = wrapper.findAll('button').find((b) => b.text() === 'Reply');
    await reply?.trigger('click');
    await nextTick();
    await wrapper.get('textarea').setValue('Return it.');
    await wrapper.get('form').trigger('submit');

    expect(threads.reply).toHaveBeenCalledWith('a', 'Return it.', false);
  });

  it('asks the agent about the thread, and says so', async () => {
    const { wrapper, threads } = card(comment('a'));

    const ask = wrapper.findAll('button').find((b) => b.text() === 'Ask agent');
    await ask?.trigger('click');

    expect(threads.ask).toHaveBeenCalledWith('a');
    expect(wrapper.text()).toContain('Asked');
  });

  it('says Asked on a thread the agent answers, though asked from elsewhere', async () => {
    const answering = ref<string | null>('a');
    const { wrapper } = card(comment('a'), [], false, {}, ref(null), answering);
    const asks = () => wrapper.findAll('button').some((b) => b.text() === 'Ask agent');

    expect(asks()).toBe(false);
    expect(wrapper.text()).toContain('Asked');

    answering.value = 'other';
    await nextTick();
    expect(asks()).toBe(true);
  });

  it('offers no Ask under the last word of the agent', () => {
    const asks = (wrapper: ReturnType<typeof card>['wrapper']) =>
      wrapper.findAll('button').some((b) => b.text() === 'Ask agent');

    expect(asks(card(comment('a', { author: 'agent' })).wrapper)).toBe(false);
    expect(asks(card(comment('a'), [comment('b', { parent: 'a', author: 'agent' })]).wrapper)).toBe(
      false,
    );
    expect(
      asks(
        card(comment('a'), [
          comment('b', { parent: 'a', author: 'agent' }),
          comment('c', { parent: 'a' }),
        ]).wrapper,
      ),
    ).toBe(true);
  });

  it('saves a reply and asks with Ctrl+Shift+Enter', async () => {
    const { wrapper, threads } = card(comment('a'));

    const reply = wrapper.findAll('button').find((b) => b.text() === 'Reply');
    await reply?.trigger('click');
    await nextTick();
    const area = wrapper.get('textarea');
    await area.setValue('And this one?');
    await area.trigger('keydown', { key: 'Enter', ctrlKey: true, shiftKey: true });

    expect(threads.reply).toHaveBeenCalledWith('a', 'And this one?', true);
  });

  it('keeps a reply typed and not saved when the card comes back', async () => {
    localStorage.clear();
    const first = card(comment('a')).wrapper;
    await first
      .findAll('button')
      .find((b) => b.text() === 'Reply')
      ?.trigger('click');
    await nextTick();
    await first.get('textarea').setValue('Half an answer');
    first.unmount();

    const again = card(comment('a')).wrapper;

    expect(again.get('textarea').element.value).toBe('Half an answer');
    localStorage.clear();
  });

  it('keeps an edit typed and not saved, and drops one brought back', async () => {
    localStorage.clear();
    const first = card(comment('a')).wrapper;
    await first
      .findAll('button')
      .find((b) => b.text() === 'Edit')
      ?.trigger('click');
    await nextTick();
    await first.get('textarea').setValue('Body of a, better');
    first.unmount();

    const again = card(comment('a')).wrapper;
    expect(again.get('textarea').element.value).toBe('Body of a, better');
    await again.get('textarea').setValue('Body of a');
    again.unmount();

    expect(card(comment('a')).wrapper.find('textarea').exists()).toBe(false);
  });

  it('edits a reply of the reader in place, in a box that takes the keyboard', async () => {
    localStorage.clear();
    const { wrapper } = card(
      comment('a'),
      [
        comment('b', { parent: 'a', author: 'agent', body: 'An answer.' }),
        comment('c', { parent: 'a', body: 'My reply.' }),
      ],
      true,
    );
    const mine = wrapper.findAll('.talk-reply')[1]!;
    expect(wrapper.findAll('.talk-reply')[0]!.find('button').exists()).toBe(false);

    await mine
      .findAll('button')
      .find((b) => b.text() === 'Edit')
      ?.trigger('click');
    await nextTick();
    const area = wrapper.get('textarea');
    expect(area.element.value).toBe('My reply.');
    expect(document.activeElement).toBe(area.element);
    await area.setValue('My reply, better.');
    await wrapper.get('form').trigger('submit');

    expect(wrapper.emitted('edit')).toEqual([['c', 'My reply, better.']]);
    expect(wrapper.find('textarea').exists()).toBe(false);
    wrapper.unmount();
  });

  it('deletes a reply of the reader alone', async () => {
    const { wrapper } = card(comment('a'), [comment('c', { parent: 'a', body: 'My reply.' })]);

    await wrapper
      .get('.talk-reply')
      .findAll('button')
      .find((b) => b.text() === 'Delete')
      ?.trigger('click');

    expect(wrapper.emitted('remove')).toEqual([['c']]);
  });

  it('freezes the words the agent answered, and keeps the thread deletable', () => {
    localStorage.clear();
    const { wrapper } = card(comment('a'), [
      comment('bb', { parent: 'a', body: 'Asked.' }),
      comment('ccc', { parent: 'a', author: 'agent', body: 'An answer.' }),
      comment('dddd', { parent: 'a', body: 'Not answered yet.' }),
    ]);
    const buttons = (el: Pick<DOMWrapper<Element>, 'findAll'>) =>
      el.findAll('button').map((b) => b.text());
    const [asked, , open] = wrapper.findAll('.talk-reply');

    expect(buttons(asked!)).toEqual([]);
    expect(buttons(open!)).toEqual(['Edit', 'Delete']);
    expect(buttons(wrapper.get('.talk-foot'))).not.toContain('Edit');
    expect(buttons(wrapper.get('.talk-foot'))).toContain('Delete');
  });

  it('opens no box on a word the agent answered since its edit was typed', () => {
    localStorage.clear();
    write(threadSlot('a', 'edit'), 'Body of a, better');

    const { wrapper } = card(comment('a'), [comment('bb', { parent: 'a', author: 'agent' })]);
    expect(wrapper.find('textarea').exists()).toBe(false);
    localStorage.clear();
  });

  it('says where a moved thread went, and leads there', async () => {
    const { wrapper, threads } = card(comment('a@old', { commit: 'old' }), [], false, {
      'a@old': { id: 'a', commit: 'abc' },
    });

    const tag = wrapper.get('.talk-moved');
    expect(tag.text()).toContain('moved to abc');
    expect(wrapper.text()).not.toContain('previous');
    expect(wrapper.find('textarea').exists()).toBe(false);
    expect(wrapper.findAll('button').some((b) => b.text() === 'Reply')).toBe(false);
    await tag.trigger('click');

    expect(threads.follow).toHaveBeenCalledWith('a');
  });

  it('takes no reply and no Done on a previous remark', () => {
    const { wrapper } = card(comment('a', { commit: 'old' }));

    expect(wrapper.find('input[type="checkbox"]').exists()).toBe(false);
    expect(wrapper.findAll('button').some((b) => b.text() === 'Reply')).toBe(false);
  });
});

describe('a remark for Gerrit', () => {
  const mark = (state: 'staged' | 'sent') => ({
    state,
    patchSet: 2,
    resolve: false,
    id: null,
    sentAt: null,
  });
  const gerritCard = (remark: Comment, onGerrit: boolean | Side[] = true) =>
    card(remark, [], false, {}, ref(null), ref(null), onGerrit);
  const boxes = (wrapper: ReturnType<typeof card>['wrapper']) =>
    wrapper.findAll('.talk-done-box').map((box) => box.text());

  it('is staged with the For Gerrit box, on a version that Gerrit holds', async () => {
    const { wrapper, threads } = gerritCard(comment('a'));

    await wrapper.findAll('.talk-done-box input')[1]!.setValue(true);

    expect(threads.setGerrit).toHaveBeenCalledWith('a', true);
  });

  it('has no For Gerrit box on a version that Gerrit does not hold', () => {
    expect(boxes(gerritCard(comment('a'), false).wrapper)).toEqual(['Done']);
  });

  // Two patch sets: Gerrit takes the right column only.
  const on = (side: Side): Anchor => ({
    file: 'a.c',
    side,
    startLine: 3,
    endLine: 3,
    startChar: null,
    endChar: null,
    blob: null,
    lineHash: null,
    context: [],
  });

  it('has the For Gerrit box on the right column of two patch sets', () => {
    const remark = comment('a', { anchor: on('new') });
    expect(boxes(gerritCard(remark, ['new']).wrapper)).toEqual(['Done', 'For Gerrit']);
  });

  it('has no For Gerrit box on the left column of two patch sets', () => {
    const remark = comment('a', { anchor: on('old') });
    expect(boxes(gerritCard(remark, ['new']).wrapper)).toEqual(['Done']);
  });

  it('says it goes to Gerrit, and is no work to mark done', () => {
    const { wrapper } = gerritCard(comment('a', { gerrit: mark('staged') }));

    expect(wrapper.get('.talk-tag-gerrit').text()).toBe('for Gerrit');
    expect(boxes(wrapper)).toEqual(['For Gerrit']);
  });

  it('says which reply goes to Gerrit: the newest', () => {
    const remark = comment('a', { gerrit: mark('staged') });
    const replies = [
      comment('bb', { parent: 'a', author: 'agent' }),
      comment('ccc', { parent: 'a', author: 'agent' }),
    ];
    const { wrapper } = card(remark, replies, false, {}, ref(null), ref(null), true);

    const tagged = wrapper
      .findAll('.talk-reply')
      .map((reply) => reply.find('.talk-tag-gerrit').exists());
    expect(tagged).toEqual([false, true]);
  });

  it('lets the reader edit the reply of the agent that goes to Gerrit', () => {
    const remark = comment('a', { gerrit: mark('staged') });
    const replies = [comment('bb', { parent: 'a', author: 'agent' })];
    const { wrapper } = card(remark, replies, false, {}, ref(null), ref(null), true);

    const reply = wrapper.get('.talk-reply');
    expect(reply.findAll('.action').map((b) => b.text())).toEqual(['Edit']);
  });

  it('keeps that reply read only while an older patch set is on the screen', async () => {
    const remark = comment('a', { gerrit: mark('staged') });
    const replies = [comment('bb', { parent: 'a', author: 'agent' })];
    const { wrapper } = card(remark, replies, false, {}, ref(null), ref(null), true);
    await wrapper.setProps({ readOnly: true });

    expect(wrapper.get('.talk-reply').findAll('.action')).toHaveLength(0);
  });

  it('is read only once it is a draft on Gerrit', () => {
    const { wrapper } = gerritCard(comment('a', { gerrit: mark('sent') }));

    expect(wrapper.get('.talk-tag-gerrit').text()).toBe('draft on Gerrit');
    expect(boxes(wrapper)).toEqual([]);
    expect(wrapper.findAll('.action').map((b) => b.text())).not.toContain('Edit');
  });
});
