// One row, cut into the pieces a template can paint.
//
// A row carries three sets of spans: the syntax classes, the intra-line
// marks, and the places the word under the pointer stands. They overlap
// freely, so the row is cut at every boundary of any of them and each piece
// knows all three facts.

import type { InjectionKey, Ref } from 'vue';
import type { Run } from '@/diff/hover';
import type { Row, Span, WordSpan } from '@/api/types';

/// True while the file is read without its syntax colors.
///
/// Provided rather than passed: a row is drawn in eight places of the diff
/// view, and this says the same thing to all of them.
export const PLAIN: InjectionKey<Ref<boolean>> = Symbol('plain rows');

/// The same empty array every time, so a plain row is not cut again on
/// every paint.
const NO_SPANS: Span[] = [];

export interface Segment {
  text: string;
  /** The syntax classes, empty when nothing claims the piece. */
  cls: string;
  /** True when the piece is part of what changed inside the line. */
  changed: boolean;
  /** True when the piece is inside the range a comment covers. */
  marked: boolean;
  /** True when the piece is the word the pointer is on. */
  same: boolean;
  /** True when the piece is one tab, which the page marks with `»`. */
  tab: boolean;
  /** True when the piece is whitespace at the end of an added line. */
  wsError: boolean;
}

/** A range of the row, in UTF-16 units, that a comment covers. */
export interface Mark {
  start: number;
  end: number;
}

export function segments(row: Row, mark?: Mark, hovered: Run[] = [], plain = false): Segment[] {
  const text = row.text;
  if (text === '') {
    return [];
  }

  // The syntax spans are what a plain row leaves out. The intra-line marks
  // stay: they say what changed, which is what the reader came for.
  const tokens = plain ? NO_SPANS : clamp(row.tokens ?? [], text.length);
  const words = clamp(row.words ?? [], text.length);
  const marks = mark ? clamp([mark], text.length) : [];
  const same = clamp(hovered, text.length);
  const tabs = tabsOf(text);
  const trailing = row.trailing ?? text.length;
  const spaces = [
    ...tabs,
    ...(trailing < text.length ? [{ start: trailing, end: text.length }] : []),
  ];

  if (
    tokens.length === 0 &&
    words.length === 0 &&
    marks.length === 0 &&
    same.length === 0 &&
    spaces.length === 0
  ) {
    return [
      { text, cls: '', changed: false, marked: false, same: false, tab: false, wsError: false },
    ];
  }

  const cuts = new Set<number>([0, text.length]);
  for (const span of [...tokens, ...words, ...marks, ...same, ...spaces]) {
    cuts.add(span.start);
    cuts.add(span.end);
  }

  const points = [...cuts].sort((a, b) => a - b);
  const out: Segment[] = [];

  for (let i = 0; i + 1 < points.length; i += 1) {
    const start = points[i];
    const end = points[i + 1];
    if (start >= end) {
      continue;
    }
    out.push({
      text: text.slice(start, end),
      cls: covering(tokens, start)?.cls ?? '',
      changed: covering(words, start) !== undefined,
      marked: covering(marks, start) !== undefined,
      same: covering(same, start) !== undefined,
      tab: text[start] === '\t',
      wsError: start >= trailing,
    });
  }
  return merge(out);
}

/// Each tab of the line, as a span of one unit.
function tabsOf(text: string): Mark[] {
  const out: Mark[] = [];
  for (let at = text.indexOf('\t'); at !== -1; at = text.indexOf('\t', at + 1)) {
    out.push({ start: at, end: at + 1 });
  }
  return out;
}

function clamp<T extends Span | WordSpan | Mark | Run>(spans: T[], length: number): T[] {
  return spans
    .filter((s) => s.start < s.end && s.start < length)
    .map((s) => ({ ...s, end: Math.min(s.end, length) }));
}

function covering<T extends Span | WordSpan | Mark | Run>(spans: T[], at: number): T | undefined {
  return spans.find((s) => s.start <= at && at < s.end);
}

/** Join neighbours that carry the same facts, so the DOM stays small. */
function merge(segments: Segment[]): Segment[] {
  const out: Segment[] = [];

  for (const segment of segments) {
    const last = out[out.length - 1];
    if (
      last &&
      last.cls === segment.cls &&
      last.changed === segment.changed &&
      last.marked === segment.marked &&
      last.same === segment.same &&
      last.wsError === segment.wsError &&
      // Each tab keeps its own mark.
      !last.tab &&
      !segment.tab
    ) {
      last.text += segment.text;
      continue;
    }
    out.push({ ...segment });
  }
  return out;
}
