import assert from 'node:assert/strict'
import { resolve } from 'node:path'
import test from 'node:test'
import { buildService, host, project } from '../scripts/runtime.mjs'

test('native and cross packages resolve the service reported by this Cargo invocation', () => {
  for (const [target, rust] of Object.entries({
    'darwin-arm64': 'aarch64-apple-darwin',
    'darwin-x64': 'x86_64-apple-darwin',
    'win32-x64': 'x86_64-pc-windows-gnullvm',
  })) {
    const executable = resolve(
      'custom build directory',
      target,
      target === 'win32-x64' ? 'kea.exe' : 'kea',
    )
    const actual = buildService(target, (program, args, options) => {
      assert.equal(program, 'cargo')
      assert.equal(options.cwd, resolve(project, '..'))
      assert.ok(args.includes('--locked') && args.includes('--release'))
      if (target === host) assert.ok(!args.includes('--target'))
      else assert.deepEqual(args.slice(-2), ['--target', rust])
      const artifact = {
        reason: 'compiler-artifact',
        target: { name: 'kea', kind: ['bin'] },
        executable,
      }
      return [
        JSON.stringify({
          ...artifact,
          target: { name: 'kea', kind: ['lib'] },
          executable: resolve('ignore'),
        }),
        JSON.stringify({
          ...artifact,
          target: { name: 'other', kind: ['bin'] },
          executable: resolve('wrong'),
        }),
        JSON.stringify(artifact),
        JSON.stringify({ reason: 'build-finished', success: true }),
      ].join('\r\n')
    })
    assert.equal(actual, executable)
  }
})

test('a failed or incomplete Cargo build never falls back to a staged executable', () => {
  const cross = host === 'darwin-x64' ? 'win32-x64' : 'darwin-x64'
  assert.throws(
    () =>
      buildService(cross, () => {
        throw new Error('missing linker')
      }),
    /missing linker/,
  )
  assert.throws(
    () => buildService(cross, () => JSON.stringify({ reason: 'build-finished', success: true })),
    /did not report/,
  )
  assert.throws(
    () =>
      buildService(cross, () =>
        JSON.stringify({
          reason: 'compiler-artifact',
          target: { name: 'kea', kind: ['bin'] },
          executable: 'stale/kea',
        }),
      ),
    /did not report/,
  )
})
