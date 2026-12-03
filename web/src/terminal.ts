// The colors of the terminal of the agent, from the tokens of the theme.
//
// Every theme, bundled or of the user, already sets these tokens, so the
// terminal follows the theme with no new key in a theme file.

import type { ITheme } from '@xterm/xterm';

/// What a computed style gives: a token by name.
interface Tokens {
  getPropertyValue(name: string): string;
}

/// The ANSI colors, each from the token closest in meaning.
const ANSI: Record<string, string> = {
  black: '--ink-faint',
  red: '--remove-ink',
  green: '--add-ink',
  yellow: '--tok-constant',
  blue: '--action',
  magenta: '--tok-keyword',
  cyan: '--tok-support',
  white: '--ink-quiet',
  brightBlack: '--ink-faint',
  brightRed: '--tok-variable',
  brightGreen: '--tok-string',
  brightYellow: '--merge-edge',
  brightBlue: '--tok-entity',
  brightMagenta: '--tok-keyword',
  brightCyan: '--tok-support',
  brightWhite: '--ink',
};

export function terminalTheme(tokens: Tokens): ITheme {
  const token = (name: string) => tokens.getPropertyValue(name).trim() || undefined;
  const theme: ITheme = {
    background: token('--page'),
    foreground: token('--ink'),
    cursor: token('--ink'),
    cursorAccent: token('--page'),
    selectionBackground: token('--pick'),
  };
  for (const [color, name] of Object.entries(ANSI)) {
    (theme as Record<string, string | undefined>)[color] = token(name);
  }
  return theme;
}
