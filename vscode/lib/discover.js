'use strict'
// Finds the worktrees, sessions and pull requests of a window.

const fs = require('node:fs')
const os = require('node:os')
const path = require('node:path')
const { execFile } = require('node:child_process')
const git = require('./git')
const { parseUses } = require('./window')

/**
 * Runs a program in `cwd`, or the first of several directories that exists:
 * a worktree may be gone by now. Never throws; `code` is null if it did not
 * start or was stopped.
 */
function run(cmd, args, cwd, timeout = 30_000) {
  const at = [cwd].flat().find(dir => dir !== undefined && fs.existsSync(dir))
  return new Promise(resolve => {
    execFile(cmd, args, { cwd: at, timeout, maxBuffer: 32 * 1024 * 1024 }, (error, stdout, stderr) => {
      const code = error === null ? 0 : typeof error.code === 'number' ? error.code : null
      resolve({ code, stdout, stderr: stderr || (error?.message ?? '') })
    })
  })
}

// The path as the disk spells it: macOS takes ~/code for ~/Code.
const real = dir => { try { return fs.realpathSync.native(dir) } catch { return dir } }

/** The repositories of the folders, each once, with their worktrees and remotes. */
async function readRepos(folders) {
  const dirs = new Map()
  await Promise.all(folders.map(async folder => {
    const got = await run('git', ['rev-parse', '--path-format=absolute', '--git-common-dir'], folder)
    if (got.code === 0) dirs.set(real(got.stdout.trim()), folder)
  }))
  return Promise.all([...dirs].map(async ([gitDir, folder]) => {
    const [trees, remotes, push] = await Promise.all([
      run('git', ['worktree', 'list', '--porcelain'], folder),
      run('git', ['remote', '-v'], folder),
      run('git', ['for-each-ref', '--format=%(refname:short)%09%(push:remotename)', 'refs/heads'], folder),
    ])
    return {
      gitDir,
      root: folder,
      trees: git.parseWorktrees(trees.stdout).map(t => ({ ...t, path: real(t.path) })),
      remotes: git.parseRemotes(remotes.stdout),
      push: git.parsePushRemotes(push.stdout),
      prs: [],
    }
  }))
}

/** The open pull requests of a repository on GitHub, or null if gh can't tell. */
async function readOpen(repo, cwd) {
  const fields = 'number,title,headRefName,headRefOid,headRepositoryOwner'
  const got = await run('gh', ['pr', 'list', '-R', repo, '--state', 'open', '--limit', '200', '--json', fields], cwd)
  if (got.code !== 0) return null
  try { return JSON.parse(got.stdout).map(p => ({ ...p, pr: `${repo}#${p.number}` })) } catch { return null }
}

const json = async file => { try { return JSON.parse(await fs.promises.readFile(file, 'utf8')) } catch { return null } }
const names = async dir => { try { return await fs.promises.readdir(dir) } catch { return [] } }

/** pid -> parent pid of every process, or null where that can't be told, as without `ps`. */
async function readParents() {
  const got = await run('ps', ['-axo', 'pid=,ppid='])
  if (got.code !== 0) return null
  return new Map(got.stdout.trim().split('\n').map(l => l.trim().split(/\s+/).map(Number)))
}

/**
 * The running sessions of Claude Code by their IDs, with their names, as it
 * notes them in files of its own; null where there are none, or where `parents`
 * can't tell which still run. They only make the overview nicer: without them,
 * rlp still tells which session it ran in.
 */
async function readClaude(parents, home = path.join(os.homedir(), '.claude')) {
  const files = (await names(path.join(home, 'sessions'))).filter(f => /^\d+\.json$/.test(f))
  if (files.length === 0 || parents === null) return null
  const raw = await Promise.all(files.map(f => json(path.join(home, 'sessions', f))))
  return new Map(raw
    .filter(s => typeof s?.sessionId === 'string' && typeof s.cwd === 'string' && parents.has(s.pid))
    .map(s => [s.sessionId, { id: s.sessionId, name: s.name ?? null, cwd: real(s.cwd), pid: s.pid, entry: s.entrypoint ?? '', status: s.status ?? null }]))
}

/** Who works on which pull request: { uses, running, now }, and the parent of each process. */
async function readWork(rlp) {
  const parents = await readParents()
  const [recent, running] = await Promise.all([run(rlp, ['--json', 'recent']), readClaude(parents)])
  const uses = parseUses(recent.stdout).map(u => ({ ...u, directory: real(u.directory) }))
  return { work: { uses, running, now: Date.now() }, parents: parents ?? new Map() }
}

module.exports = { run, readRepos, readOpen, readClaude, readWork }
