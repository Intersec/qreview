// The real binary, on a real repository, for the browser to talk to.

import { execFileSync, spawn, type ChildProcess } from 'node:child_process';
import { appendFileSync, mkdirSync, writeFileSync } from 'node:fs';
import { join } from 'node:path';
import { addGuide, addImages, build, type Fixture } from './fixture.ts';

export interface Running {
  url: string;
  fixture: Fixture;
  /// Kill the server and throw the repository away.
  stop(): void;
  /// Kill the server and keep it, so another one can start on it. This is
  /// how a test reads the same repository a second time.
  kill(): void;
  /// What the server wrote in its terminal so far.
  output(): string;
  /// Run a command of the agent on the repository, and answer what it
  /// printed.
  agent(args: string[]): string;
  /// The same, without blocking the test: for a `wait`, which returns only
  /// once the page asks something.
  agentLater(args: string[]): Promise<string>;
}

export const BINARY = join(import.meta.dirname, '..', '..', 'target', 'release', 'qreview');

/// Start qreview on a fresh fixture and wait for the address it prints.
///
/// The token is read from that line rather than forced in: the test walks the
/// same path a person does.
export async function start(
  options: {
    prev?: boolean;
    gerrit?: boolean;
    /// With `gerrit`: no `gerrit.auth.command`, so REST reads as an
    /// anonymous reader and sends no draft.
    anonymous?: boolean;
    dirty?: boolean;
    /// One more change on top, which adds a Markdown file.
    markdown?: boolean;
    /// One more change on top, which adds, changes and deletes images.
    images?: boolean;
    config?: object;
    /// Theme files of the user, by name, without `.css`.
    themes?: Record<string, string>;
    /// The `.qreview.json` of the repository. Git ignores it, so the
    /// series stays the same.
    repoConfig?: object;
    /// Start on a repository a previous run left behind, comments and all.
    on?: Fixture;
  } = {},
): Promise<Running> {
  const fixture = options.on ?? build();

  // A working tree with work in it. Only the suite about that asks for it:
  // it puts one more change at the top of the series.
  if (options.dirty) {
    dirty(fixture.repo);
  }
  if (options.markdown) {
    addGuide(fixture.repo);
  }
  if (options.images) {
    addImages(fixture.repo);
  }

  // No test talks to a server. qreview asks its home whether a newer
  // release is out, so every fixture says to ask nobody, and the suite that
  // is about that check names its own address.
  const config = {
    update: { url: '' },
    // The account of the fake Gerrit.
    ...(options.gerrit && !options.anonymous
      ? { gerrit: { auth: { command: [join(fixture.bin!, 'gerrit-auth')] } } }
      : {}),
    ...options.config,
  };

  mkdirSync(join(fixture.config, 'qreview'), { recursive: true });
  writeFileSync(join(fixture.config, 'qreview', 'config.json'), JSON.stringify(config, null, 2));
  if (options.themes) {
    const dir = join(fixture.config, 'qreview', 'themes');
    mkdirSync(dir, { recursive: true });
    for (const [name, css] of Object.entries(options.themes)) {
      writeFileSync(join(dir, `${name}.css`), css);
    }
  }
  if (options.repoConfig) {
    writeFileSync(join(fixture.repo, '.qreview.json'), JSON.stringify(options.repoConfig));
    appendFileSync(join(fixture.repo, '.git', 'info', 'exclude'), '.qreview.json\n');
  }
  const args = ['--no-open', '--port', '0'];
  if (!options.gerrit) {
    args.push('--no-gerrit');
  }
  if (options.prev && fixture.previous) {
    args.push('--prev', fixture.previous);
  }

  const env = {
    XDG_STATE_HOME: fixture.state,
    XDG_CONFIG_HOME: fixture.config,
    NO_COLOR: '1',
    // The fake ssh answers the query and serves the fetch.
    PATH: options.gerrit ? `${fixture.bin}:${process.env.PATH}` : process.env.PATH,
  };
  const { child, url, output } = await spawnOn(fixture.repo, args, env);

  return {
    url,
    fixture,
    stop: () => {
      child.kill('SIGTERM');
      fixture.remove();
    },
    kill: () => child.kill('SIGTERM'),
    output,
    agent: (args) =>
      execFileSync(BINARY, args, {
        cwd: fixture.repo,
        encoding: 'utf8',
        env: { ...inherited(), ...env },
      }),
    agentLater: (args) =>
      new Promise((resolve, reject) => {
        const child = spawn(BINARY, args, { cwd: fixture.repo, env: { ...inherited(), ...env } });
        let out = '';
        child.stdout?.on('data', (chunk) => (out += String(chunk)));
        child.on('error', reject);
        child.on('exit', () => resolve(out));
      }),
  };
}

/// The environment of the tests, without the configuration of the site of
/// whoever runs them: its `gerrit.auth.command` would give a real account
/// to the fake curl, which logs what it is given.
export function inherited(): NodeJS.ProcessEnv {
  const out = { ...process.env };
  delete out.QREVIEW_SITE_CONFIG;
  return out;
}

/// Start the binary on a repository and wait for the address it prints.
export async function spawnOn(
  repo: string,
  args: string[],
  env: Record<string, string | undefined>,
): Promise<{ child: ChildProcess; url: string; output: () => string }> {
  const child: ChildProcess = spawn(BINARY, args, {
    cwd: repo,
    env: { ...inherited(), ...env },
  });

  let seen = '';
  const url = await new Promise<string>((resolve, reject) => {
    const timer = setTimeout(() => reject(new Error(`qreview said nothing:\n${seen}`)), 20000);

    child.stdout?.on('data', (chunk) => {
      seen += String(chunk);
      const found = seen.match(/http:\/\/127\.0\.0\.1:\d+\/\?t=[a-f0-9]+/);
      if (found) {
        clearTimeout(timer);
        resolve(found[0]);
      }
    });
    child.stderr?.on('data', (chunk) => {
      seen += String(chunk);
    });
    child.on('exit', (code) => {
      clearTimeout(timer);
      reject(new Error(`qreview stopped with ${code}:\n${seen}`));
    });
  });

  return { child, url, output: () => seen };
}

/// Change a tracked file, stage another, and leave one untracked.
///
/// The three states a working tree can be in, so a test can say which of
/// them the review shows.
function dirty(repo: string) {
  writeFileSync(join(repo, 'src', 'long.c'), longWithAnEdit());
  writeFileSync(join(repo, 'src', 'added.py'), 'def hello():\n    return "hi there"\n');
  execFileSync('git', ['add', 'src/added.py'], { cwd: repo });
  writeFileSync(join(repo, 'src', 'nobody-added-me.c'), 'int stray(void);\n');
}

/// `long.c` as the last commit left it, with line 7 changed on top.
function longWithAnEdit(): string {
  const lines = Array.from({ length: 60 }, (_, i) => `line ${i + 1}`);
  lines[2] = 'LINE THREE';
  lines[6] = 'LINE SEVEN, NOT COMMITTED';
  lines[49] = 'LINE FIFTY';

  return `${lines.join('\n')}\n`;
}
