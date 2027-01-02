import assert from 'node:assert/strict'
import { spawnSync } from 'node:child_process'
import { copyFile, mkdir, mkdtemp, readFile, rm, writeFile } from 'node:fs/promises'
import { tmpdir } from 'node:os'
import { dirname, join } from 'node:path'
import { test } from 'node:test'
import { pathToFileURL } from 'node:url'
import { assets, vendor } from '../assets.mjs'

test('offline preparation and packaged scorer detect missing or changed assets before billing', async (t) => {
  const root = await mkdtemp(join(tmpdir(), 'kea-modeltrace-'))
  t.after(() => rm(root, { recursive: true, force: true }))
  const mirror = join(root, 'mirror')
  for (const file of ['index', 'random', 'fingerprint', 'reasoning', 'prepare', 'assets']) {
    await copyFile(new URL('../' + file + '.mjs', import.meta.url), join(root, file + '.mjs'))
  }
  for (const asset of assets) {
    const local = join(mirror, asset.path)
    await mkdir(dirname(local), { recursive: true })
    await copyFile(new URL(asset.name, vendor), local)
  }
  const prepare = (...args) =>
    spawnSync(process.execPath, ['prepare.mjs', ...args], {
      cwd: root,
      env: { ...process.env, KEA_MODELTRACE_DIR: mirror },
      encoding: 'utf8',
    })
  let calls = 0
  const { evaluate } = await import(pathToFileURL(join(root, 'index.mjs')).href)
  const run = () =>
    evaluate({
      mode: 'fingerprint',
      model: 'gpt-5.5',
      query: async () => {
        calls++
        return 'invalid'
      },
    })
  assert.notEqual(prepare('--check').status, 0)
  assert.equal((await run()).reason, 'scorer_unavailable')
  assert.equal(prepare().status, 0)
  assert.equal(prepare('--check').status, 0)
  for (const asset of assets) {
    const file = join(root, 'vendor', asset.name)
    const bytes = await readFile(file)
    bytes[0] ^= 1
    await writeFile(file, bytes)
    const audit = prepare('--check')
    assert.notEqual(audit.status, 0)
    assert.match(audit.stderr, /checksum mismatch/)
    const report = await run()
    assert.equal(report.status, 'failed')
    assert.equal(report.reason, 'scorer_unavailable')
    assert.equal(report.completed, 0)
    assert.equal(report.skipped, 3)
    assert.equal(prepare().status, 0)
  }
  assert.equal(calls, 0)
  await rm(mirror, { recursive: true, force: true })
  assert.equal(prepare().status, 0)
  assert.equal((await run()).reason, 'invalid_sample')
  assert.equal(calls, 3)
})
