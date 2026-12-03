// What the size of the window decides. The breakpoints are the ones of
// Gerrit, so a reader who knows its page on a phone knows this one.

import { onScopeDispose, ref, type Ref } from 'vue';

/// Below this width, the page is one column: the series pane becomes a
/// drawer. It is 50em, the breakpoint of the change page of Gerrit.
export const NARROW = '(max-width: 50em)';

/// Below this width, the diff opens unified, whatever the preference says.
/// Gerrit does the same below 850 px: two columns of code do not fit.
export const UNIFIED_ONLY = '(max-width: 849.98px)';

/// True while the media query matches. It follows the window as it
/// resizes, and stops when the component that asked goes away.
export function useMedia(query: string): Ref<boolean> {
  const list = window.matchMedia(query);
  const matches = ref(list.matches);
  const update = (event: MediaQueryListEvent) => {
    matches.value = event.matches;
  };
  list.addEventListener('change', update);
  onScopeDispose(() => list.removeEventListener('change', update));
  return matches;
}
