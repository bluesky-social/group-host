// A pull's pictures: a page of the console as main has it and as this
// checkout does, in one state, put where the pull's body can show them.
//
//   node harness/pictures.mjs [--new] [--base <rev>] <look's own arguments>
//                                                       `just pictures`
//
// Each is drawn by a look (look/look.mjs, whose top says its arguments)
// over a world of its own. Before is the console where this branch left
// main (or `--base`, for a pull into another branch), copied to
// target/pictures/base and served from there, over this checkout's host.
// `--new` is for what main has no page or button for: after alone.
//
// Pictures that differ go to GitHub, to `refs/pictures/<branch>`: a ref
// that is no branch, so the pull's changes hold none of them. Each run
// adds a commit there, so the pictures of earlier runs stay. They are as
// public as the repository. What to paste in the pull's body is printed.

import { execFileSync, spawnSync } from 'node:child_process';
import {
  constants,
  cpSync,
  existsSync,
  mkdirSync,
  mkdtempSync,
  readFileSync,
  readdirSync,
  rmSync
} from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { root } from './world.mjs';

const REPO = 'bluesky-social/group-host';
const GITHUB = `https://github.com/${REPO}.git`;

const say = (line) => console.log(`==> ${line}`);
const fail = (why) => {
  say(why);
  process.exit(1);
};
const git = (args, options) =>
  execFileSync('git', args, { cwd: root, encoding: 'utf8', ...options }).trim();
/// git, talking to GitHub as whoever `gh` is signed in as.
const remote = (...args) =>
  git(['-c', 'credential.helper=', '-c', 'credential.helper=!gh auth git-credential', ...args]);

const look = process.argv.slice(2);
const taken = (flag, values) => {
  const at = look.indexOf(flag);
  return at === -1 ? null : look.splice(at, 1 + values);
};
const fresh = taken('--new', 0) !== null;
const base = taken('--base', 1)?.[1];
for (const flag of ['--out', '--web', '--up', '--text'])
  if (look.includes(flag)) fail(`${flag}: not for a pull's pictures`);
const branch = git(['branch', '--show-current']);
if (!branch || branch === 'main') fail('on no branch of its own: a pull is from one');

const dir = join(root, 'target/pictures');

/// The pictures of a look at the console in `web`, drawn into
/// target/pictures/<side>: their names. Naming `web`, even this
/// checkout's, keeps a look off a world `look-up` keeps, whose groups
/// earlier looks have changed.
function draw(side, web) {
  const out = join(dir, side);
  rmSync(out, { recursive: true, force: true });
  mkdirSync(out, { recursive: true });
  say(`drawing ${side}`);
  const args = [join(root, 'harness/look/look.mjs'), ...look, '--out', out, '--web', web];
  const { status } = spawnSync(process.execPath, args, { cwd: root, stdio: 'inherit' });
  return status === 0 ? readdirSync(out).filter((f) => f.endsWith('.png')) : null;
}

/// The console as `rev` has it, ready to serve: its web/, with this
/// checkout's packages, and the lexicons its types are made from.
function consoleAt(rev) {
  const at = join(dir, 'base');
  const web = join(at, 'web');
  const packages = join(web, 'node_modules');
  const ours = join(root, 'web/node_modules');
  const lock = (modules) => readFileSync(join(modules, '.package-lock.json'), 'utf8');
  mkdirSync(web, { recursive: true });
  for (const f of readdirSync(web))
    if (f !== 'node_modules') rmSync(join(web, f), { recursive: true });
  rmSync(join(at, 'lexicons'), { recursive: true, force: true });
  if (!existsSync(join(packages, '.package-lock.json')) || lock(packages) !== lock(ours)) {
    rmSync(packages, { recursive: true, force: true });
    // Cloned, where the disk can, rather than copied.
    const mode = constants.COPYFILE_FICLONE;
    cpSync(ours, packages, { recursive: true, verbatimSymlinks: true, mode });
  }
  const tar = execFileSync('git', ['archive', rev, 'web', 'lexicons'], {
    cwd: root,
    maxBuffer: 1 << 30
  });
  execFileSync('tar', ['-x', '-C', at], { input: tar });
  execFileSync('npm', ['run', 'lex'], { cwd: web, stdio: ['ignore', 'ignore', 'inherit'] });
  return web;
}

/// `files` put in a commit on refs/pictures/<branch>: where each is read,
/// by its name.
function publish(files) {
  const ref = `refs/pictures/${branch}`;
  const index = mkdtempSync(join(tmpdir(), 'pictures-'));
  const env = { ...process.env, GIT_INDEX_FILE: join(index, 'index') };
  for (const f of files) {
    const blob = git(['hash-object', '-w', join(dir, f)]);
    git(['update-index', '--add', '--cacheinfo', `100644,${blob},${f}`], { env });
  }
  const tree = git(['write-tree'], { env });
  rmSync(index, { recursive: true });
  const parent = remote('ls-remote', GITHUB, ref).split('\t')[0];
  if (parent) remote('fetch', '--quiet', GITHUB, ref);
  const under = parent ? ['-p', parent] : [];
  const commit = git(['commit-tree', tree, ...under, '-m', `Pictures for ${branch}`]);
  remote('push', '--quiet', GITHUB, `${commit}:${ref}`);
  return (f) => `https://raw.githubusercontent.com/${REPO}/${commit}/${f}`;
}

const after = draw('after', join(root, 'web'));
if (!after) fail('the look failed: what it said is above');

let before = [];
if (!fresh) {
  if (!base) git(['fetch', '--quiet', GITHUB, 'main']);
  const from = git(['merge-base', 'HEAD', base ?? 'FETCH_HEAD']);
  before = draw('before', consoleAt(from));
  if (!before)
    fail(`the console before (${from.slice(0, 8)}) cannot draw it: --new, if it has no such thing`);
}

const bytes = (side, f) => readFileSync(join(dir, side, f));
const changed = after.filter((f) => {
  const same = before.includes(f) && bytes('before', f).equals(bytes('after', f));
  if (same) say(`${f}: the same before and after, so left out`);
  return !same;
});
if (!changed.length) fail('nothing looks different: is this the state the pull changes?');

const sides = fresh ? ['after'] : ['before', 'after'];
const at = publish(changed.flatMap((f) => sides.map((side) => `${side}/${f}`)));
/// The picture as the body shows it, at the size it was seen: a phone's is
/// drawn at two pixels to one.
const shown = (side, f) => {
  const width = bytes(side, f).readUInt32BE(16) / (f.includes('-phone-') ? 2 : 1);
  return `<img width="${width}" src="${at(`${side}/${f}`)}" alt="${f.replace(/\.png$/, '')}, ${side}">`;
};
const cells = (row) => `| ${row.join(' | ')} |`;
say("for the pull's body, once you have opened each picture above:\n");
console.log(cells(sides.map((s) => s[0].toUpperCase() + s.slice(1))));
console.log(cells(sides.map(() => '---')));
for (const f of changed) console.log(cells(sides.map((side) => shown(side, f))));
