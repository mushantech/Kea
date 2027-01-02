import test from 'node:test'
import assert from 'node:assert/strict'
import { DatabaseSync } from 'node:sqlite'
import { randomUUID } from 'node:crypto'
import { mkdtemp, mkdir, writeFile, readFile, rm, readdir } from 'node:fs/promises'
import { tmpdir } from 'node:os'
import { join } from 'node:path'
import { startAccounts } from '../index.mjs'
import { localStore } from '../store.mjs'
import { discoverCC, summarizeCC } from '../cc-switch.mjs'
import { apiBase, validate, assessment, payload } from '../channel.mjs'
import { chatPage, fromTop, webLink, serverRoot } from '../../main/policy.mjs'
import { runtimeEnv } from '../../main/service.mjs'

const storeStub = {
  isAsyncEncryptionAvailable: async () => true,
  encryptStringAsync: async (s) => Buffer.from(s).reverse(),
  decryptStringAsync: async (b) => ({ result: Buffer.from(b).reverse().toString() }),
}
async function temp(t) {
  const dir = await mkdtemp(join(tmpdir(), 'kea-channel-'))
  t.after(() => rm(dir, { recursive: true, force: true, maxRetries: 4 }))
  return dir
}
async function app(t, methods = {}) {
  const root = await temp(t)
  const sent = []
  const accounts = await startAccounts({
    app: { getVersion: () => 'test', getPath: () => root },
    home: root,
    userData: root,
    resourcesPath: root,
    safeStorage: storeStub,
    showChat: async () => {},
    showSettings: async () => {},
    closeSettings: () => {},
    notify: () => {},
    startServer: async (p) => {
      sent.push(p)
      return 'http://127.0.0.1:1024/'
    },
    sendServer: async (p) => sent.push(p),
    stopServer: async () => {},
    onModelChange: () => {},
    ...methods,
  })
  t.after(() => accounts.close())
  return { accounts, root, sent }
}
function channel() {
  return {
    label: 'Alpha',
    provider: 'chat',
    baseUrl: 'https://alpha.example.test/v1',
    secret: randomUUID(),
  }
}
test('CC SQLite and custom directory are read-only, provider-specific and redact secrets', async (t) => {
  const home = await temp(t),
    appData = join(home, 'app'),
    dbDir = join(home, 'db')
  await mkdir(dbDir)
  await mkdir(join(appData, 'com.ccswitch.desktop'), { recursive: true })
  await writeFile(
    join(appData, 'com.ccswitch.desktop/app_paths.json'),
    JSON.stringify({ app_config_dir_override: '~/db' }),
  )
  const key = randomUUID(),
    path = join(dbDir, 'cc-switch.db')
  const db = new DatabaseSync(path)
  db.exec('CREATE TABLE providers(id TEXT, app_type TEXT, name TEXT, settings_config TEXT)')
  const add = (tag, c) =>
    db
      .prepare('INSERT INTO providers VALUES (?,?,?,?)')
      .run(randomUUID(), tag, tag, JSON.stringify(c))
  add('codex', {
    auth: { OPENAI_API_KEY: key },
    config:
      'model = "demo"\nmodel_provider = "gateway"\n[model_providers.gateway]\nbase_url="https://a.example.test/v1"',
  })
  add('claude', {
    env: { ANTHROPIC_BASE_URL: 'https://b.example.test', ANTHROPIC_AUTH_TOKEN: key },
  })
  add('claude-desktop', { env: {} })
  add('gemini', { env: { GEMINI_API_KEY: '$' + '{GEMINI_API_KEY}' } })
  add('codex', { auth: { tokens: { access_token: key } }, config: 'model = "example"' })
  add('other', { options: { baseURL: 'http://external.example.test', apiKey: key } })
  add('codex', { config: 'invalid toml' })
  db.close()
  const prior = await readFile(path)
  const result = discoverCC({ home, appData })
  assert.equal(result.status, 'found')
  assert.equal(result.skipped, 2)
  assert.deepEqual(result.items.map((c) => c.action).sort(), [
    'chatgpt',
    'claude',
    'import',
    'import',
    'key',
  ])
  assert.equal(result.items.find((c) => c.model === 'demo').provider, 'responses')
  assert.equal(result.items.find((c) => c.app === 'claude').provider, 'messages-bearer')
  assert(!JSON.stringify(summarizeCC(result)).includes(key))
  assert((await readFile(path)).equals(prior))
  assert.deepEqual(await readdir(dbDir), ['cc-switch.db'])
})
test('An unavailable Windows roaming directory cannot block first launch or local CC Switch scanning', async (t) => {
  const home = await temp(t)
  const cc = join(home, '.cc-switch')
  await mkdir(cc)
  await writeFile(
    join(cc, 'config.json'),
    JSON.stringify({
      apps: {
        opencode: {
          providers: {
            test: {
              name: 'Synthetic local provider',
              settingsConfig: {
                options: { baseURL: 'http://127.0.0.1:8765/v1', apiKey: 'local-test' },
              },
            },
          },
        },
      },
    }),
  )
  let shown = 0
  const { accounts } = await app(t, {
    app: {
      getVersion: () => 'test',
      getPath: () => {
        throw Error('Roaming unavailable')
      },
    },
    home,
    showSettings: () => {
      shown++
    },
  })
  await accounts.ready()
  assert.equal(shown, 1)
  assert.equal((await accounts.invoke('state')).cc.items.length, 1)
})
test('Remote endpoints require HTTPS, local endpoints can omit keys', () => {
  const c = channel()
  assert.equal(apiBase('http://127.0.0.1:4444/', c.provider), 'http://127.0.0.1:4444')
  validate({ ...c, baseUrl: 'http://[::1]:2026', secret: '' })
  for (const baseUrl of [
    'http://model.example.test',
    'https://x@example.org',
    'https://example.org/v1?key=oops',
    'javascript:0',
    'https://example.org/v1/messages',
  ])
    assert.throws(() => validate({ ...c, baseUrl }))
  assert.throws(() => validate({ ...c, provider: 'claude-platform' }))
  assert.throws(() => validate({ ...c, label: c.secret }))
})
test('Stored credentials never appear in channel views or transfer to a replacement endpoint', async (t) => {
  const c = channel()
  let reject = false,
    probes = 0
  const { accounts, root, sent } = await app(t, {
    probe: async () => {
      probes++
      return [{ id: 'm' }, { id: c.secret }]
    },
    sendServer: async () => {
      if (reject) throw Error(c.secret)
    },
  })
  const state = await accounts.invoke('api', c)
  assert(!JSON.stringify(state).includes(c.secret))
  assert.equal(state.channels[0].models.length, 1)
  assert(!(await readFile(join(root, 'channels.v1'))).includes(c.secret))
  const id = state.active
  await accounts.invoke('start', { id })
  assert(sent[0].secret === c.secret)
  await assert.rejects(
    accounts.invoke('api', { ...c, id, baseUrl: 'https://example.test/b', secret: '' }),
    /API key/,
  )
  await assert.rejects(
    accounts.invoke('configure', { id, label: 'test', model: 'unlisted' }),
    /Select a model/,
  )
  assert.equal(probes, 1)
  reject = true
  await assert.rejects(accounts.invoke('protect', { protection: 'off' }), /did not confirm/)
  assert.equal((await accounts.invoke('state')).protection, 'failures')
  const profile = await localStore(root, storeStub).load()
  assert.equal(profile.protection, 'failures')
  assert.equal(profile.launched, true)
})
test('Cancelling discovery prevents a concurrent save, manual entry is a fallback', async (t) => {
  let delayed = true
  const { accounts } = await app(t, {
    probe: (_bin, _channel, _input, signal) =>
      delayed
        ? new Promise((_, reject) => signal.addEventListener('abort', () => reject(signal.reason)))
        : Promise.reject(Error()),
  })
  const request = accounts.invoke('api', channel())
  await assert.rejects(accounts.invoke('api', channel()), /current change/)
  await accounts.invoke('cancel')
  await assert.rejects(request, /Cancelled/)
  assert.equal((await accounts.invoke('state')).channels.length, 0)
  delayed = false
  const data = await accounts.invoke('api', { ...channel(), provider: 'messages' })
  assert.equal(data.active, null)
  assert(!data.channels[0].ready)
  const settings = { id: data.channels[0].id, label: 'Local model', model: 'manual' }
  await assert.rejects(accounts.invoke('configure', settings), /output token limit/)
  const next = await accounts.invoke('configure', { ...settings, maxOutput: 8192 })
  assert.equal(next.active, settings.id)
  assert(next.channels[0].ready)
})
test('Locked or damaged credentials are preserved without a plaintext fallback', async (t) => {
  const root = await temp(t)
  const data = { version: 1, channels: [channel()] }
  const path = join(root, 'channels.v1')
  const store = localStore(root, storeStub)
  await store.save(data)
  const before = await readFile(path)
  const unavailable = localStore(root, {
    ...storeStub,
    isAsyncEncryptionAvailable: async () => false,
  })
  await assert.rejects(unavailable.load(), /Unlock/)
  await assert.rejects(unavailable.save(data), /Unlock/)
  assert((await readFile(path)).equals(before))
  await writeFile(path, 'broken')
  await assert.rejects(store.load(), /preserved/)
  assert.equal(await readFile(path, 'utf8'), 'broken')
})
test('Learning evidence is confined to the exact model and effort', () => {
  const result = { model: 'demo', effort: 'auto', mode: 'reasoning', status: 'pass' }
  const reports = [
    result,
    { ...result, effort: 'high', status: 'review' },
    {
      ...result,
      mode: 'fingerprint',
      match: 'different',
      candidate: 'Never expose this description',
    },
  ]
  const values = assessment(reports)
  assert.equal(values.length, 2)
  assert.equal(values[0].risk, true)
  assert.equal(values[1].passed, false)
  assert.equal(assessment([{ ...result, status: 'inconclusive' }, result])[0].passed, false)
  assert.equal(
    assessment([
      { ...result, status: 'failed' },
      { ...result, status: 'review' },
    ])[0].risk,
    true,
  )
  const data = payload(
    { ...channel(), id: 'demo', model: 'demo', models: [{ id: 'demo' }], reports },
    'tested',
  )
  assert(!JSON.stringify(data).includes('Never expose'))
})
test('Only a trusted top frame can open settings, and links are HTTP(S) only', () => {
  const root = 'http://127.0.0.1:4444/'
  assert(serverRoot(root))
  assert(!serverRoot(root + '#chat'))
  assert(chatPage(root + '?builtin#foo', root))
  assert(!chatPage(root + 'ui/index.html', root))
  const mainFrame = { url: root },
    sender = { mainFrame },
    win = { webContents: sender, isDestroyed: () => false }
  const trusted = (url) => chatPage(url, root)
  assert(fromTop({ sender, senderFrame: mainFrame }, win, trusted))
  assert(!fromTop({ sender, senderFrame: { url: root } }, win, trusted))
  assert(!fromTop({ sender: { mainFrame }, senderFrame: mainFrame }, win, trusted))
  for (const url of [
    'file:///tmp',
    'mailto:x',
    'javascript:alert(1)',
    'http://name:pass@example.org/',
    'https://example.org/\\abc',
  ])
    assert(!webLink(url))
  assert.equal(webLink('https://example.org/foo#bar'), 'https://example.org/foo#bar')
  const system = runtimeEnv('resources', { Path: 'other' }, 'win32')
  assert.equal(system.KEA_BASH, join('resources', 'git', 'bin', 'bash.exe'))
  assert.equal(system.Path.split(';').at(-1), 'other')
})
