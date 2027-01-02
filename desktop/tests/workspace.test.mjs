import test from 'node:test'
import assert from 'node:assert/strict'
import { mkdtemp, rm, readFile, readdir, writeFile } from 'node:fs/promises'
import { tmpdir } from 'node:os'
import { join } from 'node:path'
import { openWorkspace } from '../main/workspace.mjs'

const storage = {
  isAsyncEncryptionAvailable: async () => true,
  encryptStringAsync: async (s) => Buffer.from(s).reverse(),
  decryptStringAsync: async (b) => ({ result: Buffer.from(b).reverse().toString() }),
}
async function setup(t) {
  const dir = await mkdtemp(join(tmpdir(), 'kea-drafts-'))
  t.after(() => rm(dir, { recursive: true, force: true, maxRetries: 5 }))
  const warnings = []
  const open = (keychain = storage, profile = 'a') =>
    openWorkspace(dir, keychain, (message) => warnings.push(message), profile)
  return { dir, open, warnings }
}
test('Restart restores drafts with receipts but cannot carry tools, access or pending execution', async (t) => {
  const { dir, open } = await setup(t)
  const workspace = await open()
  const id = 'a'.repeat(32)
  workspace.update('last', 'chat-' + id)
  workspace.update('theme', 'dark')
  workspace.update('access', 'full')
  workspace.update('last', '../session')
  workspace.update('queue:default', [{ text: 'First follow-up', id, run: true }])
  workspace.update('composer:default', { text: '未发送的草稿', id, secret: 'ignore' })
  workspace.update('revision:default', {
    text: 'Edit',
    at: 'first',
    head: 'new',
    operation: id,
    access: 'full',
  })
  await workspace.flush()
  const next = await open()
  assert.deepEqual(next.read().values, {
    last: 'chat-' + id,
    theme: 'dark',
    'composer:default': { text: '未发送的草稿', id },
    'queue:default': [{ id, text: 'First follow-up', pauseAfter: false }],
    'revision:default': { text: 'Edit', at: 'first', head: 'new', operation: id },
  })
  const [file] = await readdir(dir)
  assert(!(await readFile(join(dir, file))).includes('First follow-up'))
  assert.deepEqual((await open(storage, 'b')).read().values, {})
  next.update('composer:default', null)
  next.update('revision:default', null)
  next.update('queue:default', [])
  await next.flush()
  assert.deepEqual((await open()).read().values, { last: 'chat-' + id, theme: 'dark' })
})
test('A locked store never overwrites a previous draft. An in-flight write preserves the latest edit.', async (t) => {
  const { dir, open, warnings } = await setup(t)
  const gate = Promise.withResolvers()
  const ws = await open({
    ...storage,
    encryptStringAsync: async (s) => {
      await gate.promise
      return storage.encryptStringAsync(s)
    },
  })
  ws.update('composer:demo', { text: 'early' })
  const first = ws.flush()
  ws.update('composer:demo', { text: 'latest' })
  const second = ws.flush()
  gate.resolve()
  await Promise.all([second, first])
  assert.equal((await open()).read().values['composer:demo'].text, 'latest')
  const blocked = await open({ ...storage, getSelectedStorageBackend: () => 'basic_text' })
  assert.match(blocked.read().warning, /preserved/)
  blocked.update('composer:demo', { text: 'temporary' })
  await blocked.flush()
  assert.equal((await open()).read().values['composer:demo'].text, 'latest')
  const [file] = await readdir(dir)
  await writeFile(join(dir, file), 'corrupt')
  const broken = await open()
  broken.update('last', 'demo')
  await broken.flush()
  assert.equal(await readFile(join(dir, file), 'utf8'), 'corrupt')
  assert.deepEqual(warnings, [])
})
test('No plaintext fallback is written when the keychain is unavailable', async (t) => {
  const { dir, open, warnings } = await setup(t)
  let available = false
  const ws = await open({ ...storage, isAsyncEncryptionAvailable: async () => available })
  ws.update('composer:default', { text: 'preserve this' })
  await ws.flush()
  assert.deepEqual(await readdir(dir), [])
  assert.equal(warnings.length, 1)
  assert.equal(ws.read().values['composer:default'].text, 'preserve this')
  available = true
  await ws.flush()
  assert.equal((await open()).read().values['composer:default'].text, 'preserve this')
})
