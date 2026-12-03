// A real repository for the browser to review.
//
// The same rule as the Rust fixtures: real git commands, a fixed author and
// a fixed clock, and a temporary directory that goes away with the test run.

import { execFileSync } from 'node:child_process';
import { chmodSync, mkdtempSync, mkdirSync, readFileSync, writeFileSync, rmSync } from 'node:fs';
import { dirname, join } from 'node:path';
import { tmpdir } from 'node:os';
import { crc32, deflateSync } from 'node:zlib';

export interface Fixture {
  repo: string;
  state: string;
  /// Where the preferences are written. Never the ones of the person
  /// running the tests.
  config: string;
  /// An older version of the last change, for `--prev`.
  previous?: string;
  /// A directory holding a fake `ssh`, for the Gerrit tests.
  bin?: string;
  remove(): void;
}

let clock = 0;

function git(repo: string, args: string[]): string {
  return execFileSync('git', args, {
    cwd: repo,
    encoding: 'utf8',
    env: { ...process.env, LC_ALL: 'C' },
  }).trim();
}

function write(repo: string, path: string, content: string | Uint8Array) {
  const full = join(repo, path);
  mkdirSync(dirname(full), { recursive: true });
  writeFileSync(full, content);
}

function commit(repo: string, subject: string, trailer?: string) {
  clock += 1;
  const minute = String(clock % 60).padStart(2, '0');
  const date = `2026-01-01T00:${minute}:00+00:00`;
  const message = trailer ? `${subject}\n\n${trailer}\n` : subject;

  git(repo, ['add', '-A']);
  git(repo, ['commit', '--allow-empty', '--date', date, '-m', message]);
}

/// A series with the shapes a reviewer meets: a modified file, a new file, a
/// rename, two hunks far apart, and a merge under the boundary.
/// A Gerrit that is a shell script.
///
/// git talks to a server over ssh, and so does the Gerrit query. One fake
/// `ssh` first on the PATH answers both: the query from a recorded file, and
/// the fetch by running git-upload-pack against a bare repository next door.
/// Nothing in the tool changes, and no socket is opened.
function fakeGerrit(base: string, repo: string): { bin: string; served: string } {
  const bare = join(base, 'origin.git');
  const server = join(base, 'server');
  const bin = join(base, 'bin');
  mkdirSync(bin);
  mkdirSync(server);

  execFileSync('git', ['init', '--quiet', '--bare', bare]);

  // A version of the change that lives on the server and nowhere else, so a
  // test can watch it being fetched.
  git(server, ['init', '--quiet', '--initial-branch=main', '.']);
  git(server, ['config', 'user.name', 'Test Author']);
  git(server, ['config', 'user.email', 'author@example.com']);
  write(server, 'src/net.blk', 'int connect_once(int fd)\n{\n    return recv(fd);\n}\n');
  git(server, ['add', '-A']);
  git(server, [
    'commit',
    '--date',
    '2026-01-01T00:00:00+00:00',
    '-m',
    'net: retry the read\n\nChange-Id: Iretryreadaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa\n',
  ]);
  const served = git(server, ['rev-parse', 'HEAD']);
  git(server, ['push', '--quiet', bare, 'HEAD:refs/changes/21/12321/1']);

  const local = git(repo, ['rev-parse', 'HEAD~2']);
  const answer = {
    project: 'myproject',
    branch: 'main',
    id: 'Iretryreadaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa',
    number: 12321,
    subject: 'net: retry the read',
    url: 'https://review.example.com/c/myproject/+/12321',
    status: 'NEW',
    patchSets: [
      {
        number: 1,
        revision: served,
        ref: 'refs/changes/21/12321/1',
        createdOn: 1750000000,
        // This version is on the server and not in the clone, so there is
        // no line to anchor this remark on until it is fetched.
        comments: [
          {
            file: 'src/net.blk',
            line: 3,
            reviewer: { name: 'Jane Reviewer', email: 'jane@example.com' },
            message: 'Where does this loop stop?',
          },
        ],
      },
      {
        number: 2,
        revision: local,
        ref: 'refs/changes/21/12321/2',
        createdOn: 1750001000,
        comments: [
          {
            file: 'src/net.blk',
            line: 3,
            reviewer: { name: 'Jane Reviewer', email: 'jane@example.com' },
            message: 'It still never stops.',
          },
          {
            file: 'src/net.blk',
            line: 3,
            reviewer: { name: 'A Developer', email: 'author@example.com' },
            message: 'A cap is coming in the next patch set.',
          },
          {
            file: 'src/net.blk',
            reviewer: { username: 'buildbot' },
            message: 'This file has no test.',
          },
          // What the Reply box of Gerrit 3 writes: no file of the change, no
          // line.
          {
            file: '/PATCHSET_LEVEL',
            reviewer: { name: 'Jane Reviewer', email: 'jane@example.com' },
            message: 'Split the cap into a change of its own.',
          },
        ],
      },
    ],
  };
  writeFileSync(
    join(bin, 'query.json'),
    `${JSON.stringify(answer)}\n{"type":"stats","rowCount":1}\n`,
  );

  // What the blame asks: which changes hold some commits. The server holds
  // the first commit of the history, and nothing else of it.
  const root = git(repo, ['rev-list', '--max-parents=0', 'HEAD']);
  const holder = {
    project: 'myproject',
    branch: 'main',
    id: 'Istarttreeaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa',
    number: 12000,
    subject: 'base: start the tree',
    url: 'https://review.example.com/c/myproject/+/12000',
    status: 'MERGED',
    patchSets: [
      { number: 1, revision: root, ref: 'refs/changes/00/12000/1', createdOn: 1740000000 },
    ],
  };
  writeFileSync(
    join(bin, 'commits.json'),
    `${JSON.stringify(holder)}\n{"type":"stats","rowCount":1}\n`,
  );

  const ssh = join(bin, 'ssh');
  writeFileSync(
    ssh,
    [
      '#!/bin/sh',
      '# A Gerrit that is a shell script. See e2e/fixture.ts.',
      'case "$*" in',
      // Every query is written down, so a test can say how many were asked
      // and what each one carried.
      `  *"gerrit query"*commit:*) echo "$*" >> ${JSON.stringify(join(bin, 'queries.log'))}; cat ${JSON.stringify(join(bin, 'commits.json'))} ;;`,
      `  *"gerrit query"*) echo "$*" >> ${JSON.stringify(join(bin, 'queries.log'))}; cat ${JSON.stringify(join(bin, 'query.json'))} ;;`,
      `  *git-upload-pack*) exec git-upload-pack ${JSON.stringify(bare)} ;;`,
      '  *) echo "fake ssh: $*" >&2; exit 1 ;;',
      'esac',
      '',
    ].join('\n'),
  );
  chmodSync(ssh, 0o755);

  // The REST API, for the drafts. It keeps what it was given: the
  // arguments in one file, and the configuration on standard input, which
  // holds the password, in another.
  const curl = join(bin, 'curl');
  const log = JSON.stringify(join(bin, 'curl.log'));
  const ids = JSON.stringify(join(bin, 'drafts.ids'));
  writeFileSync(join(bin, 'self.json'), `)]}'\n{"name":"Test Reviewer"}\n`);
  writeFileSync(
    curl,
    [
      '#!/bin/sh',
      '# The REST API of a Gerrit that is a shell script. See e2e/fixture.ts.',
      `echo "$*" >> ${JSON.stringify(join(bin, 'curl-args.log'))}`,
      'config=$(cat)',
      `echo "$config" >> ${log}`,
      `echo -- >> ${log}`,
      'case "$config" in',
      `  *accounts/self*) cat ${JSON.stringify(join(bin, 'self.json'))}; printf 200 ;;`,
      // The threads of the change, when a test wrote them.
      `  */comments\\"*) if [ -f ${JSON.stringify(join(bin, 'comments.json'))} ]; then cat ${JSON.stringify(join(bin, 'comments.json'))}; printf 200; else echo "Not found"; printf 404; fi ;;`,
      // The drafts of the reader: each one written is kept until a test
      // deletes it from drafts.ids, as a reader would on Gerrit.
      `  */drafts\\"*GET*) echo ")]}'"; printf '{"a":['; sed 's/.*/{"id":"&"}/' ${ids} 2>/dev/null | paste -sd, -; printf ']}\\n'; printf 200 ;;`,
      `  */drafts*) id="draft-$(grep -c '^--$' ${log})"; echo "$id" >> ${ids}; echo ")]}'"; echo "{\\"id\\":\\"$id\\"}"; printf 201 ;;`,
      '  *) echo "Not found"; printf 404 ;;',
      'esac',
      '',
    ].join('\n'),
  );
  chmodSync(curl, 0o755);

  git(repo, ['remote', 'add', 'origin', 'ssh://review.example.com:29418/myproject']);

  // The authorization of the fake account, as `gerrit.auth.command` gives it.
  const auth = join(bin, 'gerrit-auth');
  const basic = Buffer.from('reviewer:s3cret').toString('base64');
  writeFileSync(auth, `#!/bin/sh\necho '{"authorization":"Basic ${basic}"}'\n`);
  chmodSync(auth, 0o755);

  return { bin, served };
}

export function build(): Fixture {
  const base = mkdtempSync(join(tmpdir(), 'qreview-e2e-'));
  const repo = join(base, 'repo');
  const state = join(base, 'state');
  const config = join(base, 'config');
  mkdirSync(repo);
  mkdirSync(state);
  mkdirSync(config);

  git(repo, ['init', '--quiet', '--initial-branch=main', '.']);
  git(repo, ['config', 'user.name', 'Test Author']);
  git(repo, ['config', 'user.email', 'author@example.com']);
  git(repo, ['config', 'commit.gpgsign', 'false']);
  git(repo, ['config', 'core.autocrlf', 'false']);

  // Long enough that ten lines of context around the two changes still
  // leave a gap between the hunks for the context bar to open.
  const long = Array.from({ length: 60 }, (_, i) => `line ${i + 1}`).join('\n') + '\n';
  const huge = Array.from({ length: 2500 }, (_, i) => `int a${i + 1};`).join('\n') + '\n';

  write(repo, 'src/net.blk', 'int connect_once(int fd)\n{\n    return read(fd);\n}\n');
  write(repo, 'src/long.c', long);
  // Long enough that opening its gap in one click puts more rows on the
  // screen than the interface paints in color. Nothing else is that big,
  // and the plain state has to be reachable from a real repository.
  write(repo, 'src/huge.c', huge);
  write(repo, 'src/spacing.c', 'int spaced(void)\n{\n    return 1;\n}\n');
  // A doc comment, because its scope is `comment.block.documentation` and
  // that once reached the page as a class that broke the line in two.
  write(
    repo,
    'src/doc.h',
    '/** Return whether the field is a pointer or not.\n *\n * \\param[in] fdesc the field description\n * \\return true when it is a pointer\n */\nint is_pointer(int fdesc);\n',
  );
  write(repo, 'docs/old-name.md', '# A document\n\nIt has words in it.\n');
  commit(repo, 'base: start the tree');

  // A branch that will be merged, so the walk meets a merge.
  git(repo, ['switch', '--quiet', '-c', 'side']);
  write(repo, 'src/net.blk', 'int connect_once(int fd)\n{\n    return recv(fd);\n}\n');
  commit(repo, 'side: read with recv');

  git(repo, ['switch', '--quiet', 'main']);
  write(repo, 'src/net.blk', 'int connect_once(int fd)\n{\n    return readv(fd);\n}\n');
  commit(repo, 'main: read with readv');

  try {
    git(repo, ['merge', '--no-commit', '--no-ff', 'side']);
  } catch {
    // The conflict is the point of the fixture.
  }
  write(repo, 'src/net.blk', 'int connect_once(int fd)\n{\n    return recvmsg(fd);\n}\n');
  commit(repo, 'Merge branch side into main');

  // The series the review opens on, above the merge.
  write(
    repo,
    'src/net.blk',
    'int connect_once(int fd)\n{\n    for (;;) {\n        recv(fd);\n    }\n}\n',
  );
  write(repo, 'src/retry.h', 'int retry_count(void);\n');
  commit(repo, 'net: retry the read', 'Change-Id: Iretryreadaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa');

  // A second version of that change, so the patch set selectors have two
  // things to choose between. The first version stays reachable by its hash.
  // It drops a file of the first one, so one file is in one version only.
  const previous = git(repo, ['rev-parse', 'HEAD']);
  write(
    repo,
    'src/net.blk',
    'int connect_once(int fd)\n{\n    for (;;) {\n        recvmsg(fd);\n    }\n}\n',
  );
  rmSync(join(repo, 'src', 'retry.h'));
  git(repo, ['add', '-A']);
  git(repo, ['commit', '--amend', '--no-edit']);

  write(
    repo,
    'src/long.c',
    long.replace('line 3\n', 'LINE THREE\n').replace('line 50\n', 'LINE FIFTY\n'),
  );
  write(repo, 'src/added.py', 'def hello():\n    return "hi"\n');
  // The only change here is whitespace, so it is what a whitespace switch
  // has to hide: a tab for the indentation, and spaces at the end.
  write(repo, 'src/spacing.c', 'int spaced(void)\n{\n\treturn 1;  \n}\n');
  write(
    repo,
    'src/doc.h',
    '/** Return whether the field is a pointer or not.\n *\n * \\param[in] fdesc the field description\n * \\return true when it is a pointer\n */\nbool is_pointer(int fdesc);\n',
  );
  commit(
    repo,
    'long: touch two places far apart',
    'Change-Id: Ilongtwohunksaaaaaaaaaaaaaaaaaaaaaaaaaa',
  );

  git(repo, ['mv', 'docs/old-name.md', 'docs/new-name.md']);
  // A rename with a line of work in it. A rename alone has no diff to read,
  // and the newest change is the one a second round amends.
  write(repo, 'docs/new-name.md', '# A document\n\nIt has words in it.\nAnd one more line.\n');
  write(repo, 'src/huge.c', huge.replace('int a2480;\n', 'int zzz;\n'));
  commit(repo, 'docs: rename the document', 'Change-Id: Irenamedocaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa');

  const gerrit = fakeGerrit(base, repo);

  return {
    repo,
    state,
    config,
    previous,
    bin: gerrit.bin,
    remove: () => rmSync(base, { recursive: true, force: true }),
  };
}

/// Write the newest change again on a new base, the way a rebase does, and
/// give back its first version, for `--prev`.
///
/// The new base retitles the document and changes a line of `huge.c`. The
/// second version also rewrites the last line of the document, and keeps
/// the rest, so that git still sees the rename. So the diff between the two
/// versions holds lines of both kinds, and `huge.c` holds nothing that the
/// rebase did not bring.
export function rebaseNewest(fixture: Fixture): string {
  const repo = fixture.repo;
  const first = git(repo, ['rev-parse', 'HEAD']);
  // `git` trims what it prints, and the file ends with a newline.
  const huge = `${git(repo, ['show', 'HEAD~1:src/huge.c'])}\n`.replace('int a10;\n', 'int b10;\n');

  git(repo, ['switch', '--quiet', '--detach', 'HEAD~1']);
  write(repo, 'docs/old-name.md', '# The document\n\nIt has words in it.\n');
  write(repo, 'src/huge.c', huge);
  commit(repo, 'docs: retitle the document');

  git(repo, ['mv', 'docs/old-name.md', 'docs/new-name.md']);
  write(
    repo,
    'docs/new-name.md',
    '# The document\n\nIt has words in it.\nAnd one more line, again.\n',
  );
  write(repo, 'src/huge.c', huge.replace('int a2480;\n', 'int zzz;\n'));
  git(repo, ['add', '-A']);
  git(repo, ['commit', '--quiet', '-C', first]);
  git(repo, ['switch', '--quiet', '-C', 'main']);

  return first;
}

/// A PNG of one color. Real bytes, so the browser draws it and says its
/// size.
function png(width: number, height: number, rgb: [number, number, number]): Buffer {
  const chunk = (type: string, data: Buffer) => {
    const length = Buffer.alloc(4);
    length.writeUInt32BE(data.length);
    const body = Buffer.concat([Buffer.from(type, 'ascii'), data]);
    const crc = Buffer.alloc(4);
    crc.writeUInt32BE(crc32(body));
    return Buffer.concat([length, body, crc]);
  };
  const header = Buffer.alloc(13);
  header.writeUInt32BE(width, 0);
  header.writeUInt32BE(height, 4);
  header[8] = 8; // bits per channel
  header[9] = 2; // RGB
  const row = Buffer.concat([Buffer.from([0]), Buffer.from(Array(width).fill(rgb).flat())]);
  return Buffer.concat([
    Buffer.from([0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a]),
    chunk('IHDR', header),
    chunk('IDAT', deflateSync(Buffer.concat(Array(height).fill(row)))),
    chunk('IEND', Buffer.alloc(0)),
  ]);
}

/// A change that adds, changes and deletes an image, on top of the series.
/// It also changes an SVG, which git reads as text, adds an image too large
/// to serve, and adds an HTML page.
export function addImages(repo: string) {
  write(repo, 'docs/b.png', png(40, 20, [26, 115, 232]));
  write(repo, 'docs/gone.png', png(10, 10, [217, 48, 37]));
  write(repo, 'docs/icon.svg', svg('#e8f0fe'));
  commit(repo, 'docs: draw the first icons');

  write(repo, 'docs/a.png', png(30, 30, [30, 142, 62]));
  write(repo, 'docs/b.png', png(80, 20, [26, 115, 232]));
  rmSync(join(repo, 'docs/gone.png'));
  write(repo, 'docs/icon.svg', svg('#fce8e6'));
  // Over the 16 MiB the server serves. Zeros, so git packs it small.
  write(repo, 'docs/huge.png', Buffer.alloc(17 * 1024 * 1024));
  write(
    repo,
    'docs/page.html',
    [
      '<!doctype html>',
      '<style>h1 { color: #1a73e8; }</style>',
      '<h1 id="title">The page</h1>',
      // A script and a request, which the frame must block.
      '<script>document.getElementById("title").textContent = "ran";</script>',
      '<img src="https://example.com/a.png" alt="far">',
      '',
    ].join('\n'),
  );
  commit(repo, 'docs: redraw the icons', 'Change-Id: Iimagesaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa');
}

function svg(fill: string): string {
  return (
    '<svg xmlns="http://www.w3.org/2000/svg" width="120" height="40">\n' +
    `  <rect x="2" y="2" width="116" height="36" rx="6" fill="${fill}"/>\n` +
    // A script in the picture, which the page must never run.
    '  <script>document.title = "ran"</script>\n' +
    '</svg>\n'
  );
}

/// A Markdown file with one block of each kind, committed on top of the
/// series, so its rendered view has something to show.
export function addGuide(repo: string) {
  write(
    repo,
    'docs/flow.svg',
    '<svg xmlns="http://www.w3.org/2000/svg" width="240" height="60">' +
      '<rect x="2" y="2" width="236" height="56" rx="8" fill="#e8f0fe" stroke="#1a73e8"/>' +
      '<text x="120" y="36" text-anchor="middle" font-family="sans-serif">read → review</text>' +
      '</svg>\n',
  );
  write(
    repo,
    'docs/guide.md',
    [
      '# The guide',
      '',
      'A paragraph with **bold**, `code` and a [link](https://example.com).',
      'It runs on a second line, to [the notes](notes.md).',
      '',
      '![The flow](flow.svg)',
      '',
      '- one item',
      '  - a nested item',
      '- another item',
      '',
      '| Name | Size |',
      '|:-----|-----:|',
      '| a.c  | 12   |',
      '',
      '```c',
      'int main(void) { return 0; }',
      '```',
      '',
      '> [!WARNING]',
      '> Read this first.',
      '',
      'Raw <b>HTML</b> stays text.',
      '',
      // Longer than a screen, so the pane has to follow the diff.
      ...Array.from(
        { length: 40 },
        (_, i) => `## Section ${i + 1}\n\nThe text of section ${i + 1}.\n`,
      ),
      // One block longer than a screen: the pane follows a line inside it.
      '```',
      ...Array.from({ length: 80 }, (_, i) => `step ${i + 1}.`),
      '```',
      '',
      '```mermaid',
      'graph LR',
      '  A[read] --> B[review]',
      '```',
      '',
    ].join('\n'),
  );
  commit(repo, 'docs: write a guide', 'Change-Id: Iguidedocaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa');

  // One line deep in the file: a diff that fits on the screen and never
  // scrolls.
  const guide = join(repo, 'docs', 'guide.md');
  writeFileSync(
    guide,
    readFileSync(guide, 'utf8').replace(
      'The text of section 30.',
      'The text of section 30, said again.',
    ),
  );
  commit(repo, 'docs: reword a section', 'Change-Id: Iguiderewordaaaaaaaaaaaaaaaaaaaaaaaaaaaa');

  // Changes in several places: a paragraph, an item, a row, a line that
  // goes away, and a section far below.
  writeFileSync(
    guide,
    readFileSync(guide, 'utf8')
      .replace('`code` and a [link]', '`code`, and a [link]')
      .replace('  - a nested item\n', '  - a nested item\n  - a second nested item\n')
      .replace('| a.c  | 12   |', '| a.c  | 14   |')
      .replace('Raw <b>HTML</b> stays text.\n\n', '')
      // Wider than the diff, so the table grows past what it shows.
      .replace(
        'The text of section 20.',
        `The text of section 20, longer now: ${'and longer still, '.repeat(12)}to the end.`,
      ),
  );
  commit(repo, 'docs: rework the guide', 'Change-Id: Iguidereworkaaaaaaaaaaaaaaaaaaaaaaaaaaaa');

  // The same kinds of block in AsciiDoc, and raw HTML that must not run.
  write(
    repo,
    'docs/manual.adoc',
    [
      '= The manual',
      '',
      'A paragraph with *bold* and `code`.',
      '',
      '== Install',
      '',
      '* one item',
      '** a nested item',
      '',
      '[source,c]',
      '----',
      'int main(void) { return 0; }',
      '----',
      '',
      'image::flow.svg[The flow]',
      '',
      'WARNING: Read this first.',
      '',
      '.Sizes',
      '|===',
      '| Name | Size',
      '',
      '| a.c | 12',
      '|===',
      '',
      '++++',
      '<script>window.ran = true</script>',
      '++++',
      '',
      '[mermaid]',
      '....',
      'not a diagram',
      '....',
      '',
    ].join('\n'),
  );
  commit(repo, 'docs: write a manual', 'Change-Id: Imanualaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa');
}

/// What the REST API of Gerrit answers for the comments of the change
/// `net: retry the read`: a thread that waits, with a reply, a resolved
/// one, one on the parent side, and a question of the reader, which waits
/// for the author and not for the reader.
export const GERRIT_THREADS = {
  'src/net.blk': [
    {
      id: 'ask1',
      patch_set: 2,
      line: 3,
      // The word `for` of `    for (;;) {`.
      range: { start_line: 3, start_character: 4, end_line: 3, end_character: 7 },
      author: { name: 'Jane Reviewer' },
      message: 'Where does this loop stop?',
      unresolved: true,
      updated: '2026-11-01 10:00:00.000000000',
    },
    {
      id: 'ask2',
      in_reply_to: 'ask1',
      patch_set: 2,
      line: 3,
      author: { name: 'Test Author' },
      message: 'At the first error.',
      unresolved: true,
      updated: '2026-11-01 11:00:00.000000000',
    },
    {
      id: 'ok1',
      patch_set: 2,
      line: 1,
      author: { name: 'Jane Reviewer' },
      message: 'Rename this function.',
      unresolved: false,
      updated: '2026-11-01 09:00:00.000000000',
    },
    {
      id: 'old1',
      patch_set: 2,
      side: 'PARENT',
      line: 3,
      author: { name: 'Jane Reviewer' },
      message: 'This return was the only exit.',
      unresolved: true,
      updated: '2026-11-01 09:30:00.000000000',
    },
    {
      id: 'mine1',
      patch_set: 2,
      line: 2,
      author: { name: 'A Developer', email: 'author@example.com' },
      message: 'Can this read block?',
      unresolved: true,
      updated: '2026-11-01 12:00:00.000000000',
    },
  ],
};
