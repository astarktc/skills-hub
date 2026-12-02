#!/usr/bin/env node
// Clippy for the Windows target, from a Mac or Linux machine: the local gate's check that `cfg(windows)` code
// and its tests still compile. Without it only CI's `rust-windows` job compiles that code.
//
// cargo-xwin drives clang-cl against Microsoft's CRT and Windows SDK, which it downloads once per machine
// (about 1 GB, ~/Library/Caches/cargo-xwin on macOS). Using it accepts Microsoft's licence for them
// (https://go.microsoft.com/fwlink/?LinkId=2086102; Alex, 2026-12-01).
//
// It compiles and lints; it runs no test. A Windows-only runtime difference still shows first in CI.
import { spawnSync } from 'node:child_process'
import { existsSync } from 'node:fs'
import { delimiter, dirname, join } from 'node:path'
import { fileURLToPath } from 'node:url'

const TARGET = 'x86_64-pc-windows-msvc'
const SETUP = `Set it up once per machine:
  brew install llvm                  # clang-cl, llvm-lib and llvm-rc (Linux: your distribution's llvm and clang)
  cargo install cargo-xwin --locked`

if (process.platform === 'win32') {
  console.log('rust:clippy:windows: this is Windows, so rust:clippy already checks this target.')
  process.exit(0)
}

// Homebrew's llvm is keg-only: its tools are not on PATH unless added.
const llvmDirs = ['/opt/homebrew/opt/llvm/bin', '/usr/local/opt/llvm/bin'].filter((dir) => existsSync(dir))
const env = { ...process.env, PATH: [...llvmDirs, process.env.PATH].join(delimiter) }
const cwd = join(dirname(fileURLToPath(import.meta.url)), '..', 'src-tauri')

const quiet = (command, args) => spawnSync(command, args, { cwd, env, encoding: 'utf8' })

const missing = [
  ['cargo-xwin', quiet('cargo', ['xwin', '--version'])],
  ['clang-cl', quiet('clang-cl', ['--version'])],
]
  .filter(([, result]) => result.status !== 0)
  .map(([name]) => name)
if (missing.length > 0) {
  console.error(`rust:clippy:windows: ${missing.join(' and ')} not found.\n${SETUP}`)
  process.exit(1)
}

// The pinned toolchain needs the Windows standard library; rustup adds it in a few seconds.
const installed = quiet('rustup', ['target', 'list', '--installed'])
if (installed.status !== 0 || !installed.stdout.split('\n').includes(TARGET)) {
  const added = spawnSync('rustup', ['target', 'add', TARGET], { cwd, env, stdio: 'inherit' })
  if (added.status !== 0) process.exit(added.status ?? 1)
}

const clippy = spawnSync(
  'cargo',
  ['xwin', 'clippy', '--target', TARGET, '--all-targets', '--all-features', '--', '-D', 'warnings'],
  { cwd, env, stdio: 'inherit' },
)
process.exit(clippy.status ?? 1)
