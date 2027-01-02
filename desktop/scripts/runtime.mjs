import { createHash } from 'node:crypto'
import { createReadStream } from 'node:fs'
import { access, chmod, copyFile, mkdir, readFile, readdir, rename, rm } from 'node:fs/promises'
import { execFileSync } from 'node:child_process'
import { isAbsolute, join, resolve } from 'node:path'
import extract from '@electron-internal/extract-zip'
import seven from '7zip-bin'
import pkg from '../package.json' with { type: 'json' }

export const project = resolve(import.meta.dirname, '..')
export const cache = resolve(project, '../.cache/desktop/app')
export const output = resolve(project, '../.cache/desktop/dist')
export const host = process.platform + '-' + process.arch
const downloads = join(cache, 'downloads')
const targets = {
  'darwin-arm64': {
    rust: 'aarch64-apple-darwin',
    electron: '84f1ec67f762bcdefc201c230cbbf289259e9e095ff7327094f6a3c9776a9cb2',
    ant: 'macos_arm64',
    sha: '9785e3d9d694f4ad8761b438eaef9340d7f7a9aeaed62093cd120599ba0e36fe',
  },
  'darwin-x64': {
    rust: 'x86_64-apple-darwin',
    electron: 'f95e531c5e2c6ecc4f867b9b8f3e5d636115e4f4cd55b34acc74ff43e6119a5b',
    ant: 'macos_amd64',
    sha: '3b6d8c3cbf58feeccefea015a6b1c574928ba067897b84d83ced1678dd9917f3',
  },
  'win32-x64': {
    rust: 'x86_64-pc-windows-gnullvm',
    electron: 'ecd177071a451c969516cc945187ea1c9dcd5c95804c852081e8d36a994c7600',
    ant: 'windows_amd64',
    sha: '5a09a9a1cab197ef3f171223a1534e0812cae797bd0f039f2f06ecb439616377',
  },
}

export function artifact(target) {
  if (!Object.hasOwn(targets, target)) throw new Error('Unsupported desktop target: ' + target)
  const suffix = target === 'win32-x64' ? 'windows-x64.exe' : 'mac-' + target.split('-')[1] + '.dmg'
  return 'Kea-' + pkg.version + '-' + suffix
}

export async function sha256(path) {
  const hash = createHash('sha256')
  for await (const chunk of createReadStream(path)) hash.update(chunk)
  return hash.digest('hex')
}

// No installer-time downloads. Every runtime, cached or new, is checked before extraction.
async function asset(repo, release, name, expected) {
  const path = join(downloads, name)
  if ((await sha256(path).catch(() => '')) === expected) return path
  const tmp = path + '.' + process.pid
  try {
    const url = 'https://github.com/' + repo + '/releases/download/' + release + '/' + name
    console.log('Fetching ' + name)
    execFileSync(
      process.platform === 'win32' ? 'curl.exe' : 'curl',
      [
        '-q',
        '--fail',
        '--silent',
        '--show-error',
        '--location',
        '--proto',
        '=https',
        '--http1.1',
        '--connect-timeout',
        '25',
        '--max-time',
        '600',
        '--retry',
        '4',
        '--retry-all-errors',
        '--output',
        tmp,
        url,
      ],
      { stdio: 'inherit' },
    )
    if ((await sha256(tmp)) !== expected) throw new Error('SHA-256 mismatch for ' + name)
    await rename(tmp, path)
    return path
  } finally {
    await rm(tmp, { force: true })
  }
}

async function portableGit(runtime) {
  const zip = await asset(
    'git-for-windows/git',
    'v2.56.1.windows.2',
    'PortableGit-2.56.1.2-64-bit.7z.exe',
    '61c3b2828a05e801c8b0f70abfd6df3d8af8c25dfd117d96aadb28f6f326f391',
  )
  const git = join(runtime, 'git')
  await rm(git, { recursive: true, force: true })
  if (process.platform !== 'win32') await chmod(seven.path7za, 0o755)
  execFileSync(seven.path7za, ['x', '-y', '-o' + git, zip], { stdio: 'pipe' })
  for (const name of [
    'bin/bash.exe',
    'usr/bin/bash.exe',
    'cmd/git.exe',
    'ucrt64/bin/curl.exe',
    'LICENSE.txt',
  ])
    await access(join(git, name))
}

// Even when the package version stays the same, the desktop pipe and Rust
// service must come from this checkout. Never reuse a binary left in staging.
export function buildService(target, run = execFileSync) {
  const args = [
    'build',
    '--release',
    '--locked',
    '--bin',
    'kea',
    '--message-format=json-render-diagnostics',
  ]
  if (target !== host) args.push('--target', targets[target].rust)
  const log = run('cargo', args, {
    cwd: resolve(project, '..'),
    encoding: 'utf8',
    stdio: ['ignore', 'pipe', 'inherit'],
    maxBuffer: 16 * 1024 * 1024,
  })
  for (const line of log.trim().split(/\r?\n/)) {
    if (!line) continue
    const event = JSON.parse(line)
    if (
      event.reason === 'compiler-artifact' &&
      event.target?.name === 'kea' &&
      event.target.kind.includes('bin') &&
      event.executable &&
      isAbsolute(event.executable)
    )
      return event.executable
  }
  throw new Error(
    'Cargo did not report the Kea executable for ' + target + '. Check the Rust target and linker.',
  )
}

async function copyRuntime(target, runtime) {
  const windows = target === 'win32-x64'
  const exe = windows ? 'kea.exe' : 'kea'
  const binary = join(runtime, 'bin', exe)
  await mkdir(join(runtime, 'bin'), { recursive: true })
  await copyFile(buildService(target), binary)
  const bytes = await readFile(binary)
  const valid = windows
    ? bytes.readUInt16LE() === 0x5a4d && bytes.readUInt16LE(bytes.readUInt32LE(60) + 4) === 0x8664
    : bytes.readUInt32LE() === 0xfeedfacf &&
      bytes.readUInt32LE(4) === (target.endsWith('arm64') ? 0x100000c : 0x1000007)
  if (!valid) throw new Error('Build the Kea runtime for ' + target + ' before packaging.')
  await chmod(binary, 0o755)
  const info = targets[target]
  const ant = await asset(
    'anthropics/anthropic-cli',
    'v2.24.0',
    'ant_2.24.0_' + info.ant + '.zip',
    info.sha,
  )
  const extracted = join(cache, 'ant', target)
  await rm(extracted, { recursive: true, force: true })
  await mkdir(extracted, { recursive: true })
  await extract(ant, { dir: extracted })
  const name = windows ? 'ant.exe' : 'ant'
  const cli = join(runtime, 'bin', name)
  await copyFile(join(extracted, name), cli)
  await chmod(cli, 0o755)
  const notices = join(runtime, 'licenses')
  await mkdir(notices, { recursive: true })
  for (const file of ['LICENSE', 'LICENSE-MIT'])
    await copyFile(join(extracted, file), join(notices, 'ant-' + file))
  await copyFile(
    join(project, 'node_modules/smol-toml/LICENSE'),
    join(notices, 'smol-toml-LICENSE'),
  )
  if (windows) await portableGit(runtime)
  else {
    // Compile on the build host. A fresh Mac should never have to compile
    // Swift (or install Xcode) just to check its accessibility permissions.
    const arch = target === 'darwin-arm64' ? 'arm64' : 'x86_64'
    const mac = resolve(project, '../src/agent/sandbox/computer/macOS')
    const sources = (await readdir(mac)).filter((name) => name.endsWith('.swift')).sort()
    execFileSync(
      '/usr/bin/xcrun',
      [
        'swiftc',
        '-O',
        '-target',
        arch + '-apple-macosx13.0',
        '-file-prefix-map',
        project + '=.',
        ...sources.map((name) => join(mac, name)),
        '-o',
        join(runtime, 'bin/kea-input'),
      ],
      { stdio: 'inherit' },
    )
  }
}

export async function prepare(target) {
  const name = artifact(target)
  const runtime = join(cache, 'runtime', target)
  await mkdir(downloads, { recursive: true })
  const tag = 'v' + pkg.devDependencies.electron
  const archive = await asset(
    'electron/electron',
    tag,
    'electron-' + tag + '-' + target + '.zip',
    targets[target].electron,
  )
  await copyRuntime(target, runtime)
  return { name, runtime, archive }
}
