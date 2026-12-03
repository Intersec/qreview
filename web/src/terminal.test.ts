import { describe, expect, it } from 'vitest';

import { terminalTheme } from './terminal';

const tokens = (values: Record<string, string>) => ({
  getPropertyValue: (name: string) => values[name] ?? '',
});

describe('terminalTheme', () => {
  it('takes the page, the ink and the diff colors of the theme', () => {
    const theme = terminalTheme(
      tokens({
        '--page': ' #131416',
        '--ink': '#e8eaed',
        '--remove-ink': '#f28b82',
        '--add-ink': '#81c995',
      }),
    );

    expect(theme.background).toBe('#131416');
    expect(theme.foreground).toBe('#e8eaed');
    expect(theme.red).toBe('#f28b82');
    expect(theme.green).toBe('#81c995');
  });

  it('leaves a token that the theme lacks to xterm', () => {
    const theme = terminalTheme(tokens({}));

    expect(theme.background).toBeUndefined();
    expect(theme.magenta).toBeUndefined();
  });
});
