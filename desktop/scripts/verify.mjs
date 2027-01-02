// Native package acceptance. All paths, accounts and HTTP traffic are disposable.
import assert from 'node:assert/strict'
import { execFileSync, spawn } from 'node:child_process'
import { randomBytes } from 'node:crypto'
import { once } from 'node:events'
import { existsSync } from 'node:fs'
import { access, mkdir, mkdtemp, readFile, rm, writeFile } from 'node:fs/promises'
import { createServer } from 'node:http'
import { tmpdir } from 'node:os'
import { dirname, join } from 'node:path'
import { setTimeout as delay } from 'node:timers/promises'
import asar from '@electron/asar'
import { chromium } from 'playwright-core'
import { artifact, cache, host, output, sha256 } from './runtime.mjs'
import { acceptance } from './acceptance.mjs'

const target = process.argv[2] || host
const windows = target === 'win32-x64'
const dir = await mkdtemp(join(tmpdir(), 'kea-install-'))
const pkg = join(output, artifact(target))
const home = join(dir, 'home')
const user = join(home, 'profile')
const data = join(home, 'local agent')
let remove
const run = (program, args) =>
  execFileSync(program, args, { timeout: 180000, windowsHide: true, encoding: 'utf8' })
async function install() {
  assert.equal(
    (await readFile(pkg + '.sha256', 'utf8')).trim(),
    (await sha256(pkg)) + '  ' + artifact(target),
  )
  if (windows) {
    if (
      process.platform !== 'win32' ||
      process.env.GITHUB_ACTIONS !== 'true' ||
      process.env.RUNNER_ENVIRONMENT !== 'github-hosted'
    )
      throw Error('Silent install verification needs a disposable GitHub-hosted Windows VM.')
    const app = join(process.env.LOCALAPPDATA, 'Programs', 'kea-desktop')
    assert(
      !existsSync(app) && !existsSync(join(process.env.LOCALAPPDATA, 'Programs', 'Kea')),
      'Stop if a prior installation exists.',
    )
    run(pkg, ['/S'])
    const folder = [app, join(process.env.LOCALAPPDATA, 'Programs', 'Kea')].find((path) =>
      existsSync(join(path, 'Kea.exe')),
    )
    assert(folder, 'Did not find installed Kea.exe')
    remove = async () => {
      run(join(folder, 'Uninstall Kea.exe'), ['/S'])
      for (let i = 0; i < 100 && existsSync(join(folder, 'Kea.exe')); i++) await delay(200)
      assert(!existsSync(join(folder, 'Kea.exe')), 'Uninstall did not complete.')
    }
    return join(folder, 'Kea.exe')
  }
  assert.equal(process.platform, 'darwin')
  const volume = join(dir, 'mount')
  const app = join(dir, 'Kea.app')
  run('/usr/bin/hdiutil', ['verify', pkg])
  await mkdir(volume)
  run('/usr/bin/hdiutil', [
    'attach',
    '-readonly',
    '-nobrowse',
    '-noautoopen',
    '-mountpoint',
    volume,
    pkg,
  ])
  try {
    await access(join(volume, 'Applications'))
    run('/usr/bin/ditto', [join(volume, 'Kea.app'), app])
  } finally {
    run('/usr/bin/hdiutil', ['detach', volume])
  }
  run('/usr/bin/codesign', ['--verify', '--deep', '--strict', app])
  return join(app, 'Contents/MacOS/Kea')
}
async function packaged(exe) {
  const resources = windows ? join(dirname(exe), 'resources') : join(dirname(exe), '../Resources')
  const app = join(resources, 'app.asar')
  const files = asar.listPackage(app).map((x) => x.replaceAll('\\', '/'))
  for (const name of [
    'main.mjs',
    'preload-chat.cjs',
    'preload-settings.cjs',
    'connection/index.html',
    'build/generated/kea.svg',
    'quality/vendor/unified_bank.json',
    'quality/vendor/fingerprint-core.mjs',
    'quality/vendor/LICENSE',
    'node_modules/smol-toml/package.json',
  ])
    assert(files.includes('/' + name), 'Missing ' + name)
  assert(
    !files.some((name) =>
      /(?:^|\/)(?:\.git|\.env|\.cache|tests|credentials\.json|channels\.v1|cc-switch\.db)(?:\/|$)/i.test(
        name,
      ),
    ),
  )
  assert(!existsSync(join(resources, 'default_app.asar')))
  if (windows)
    for (const name of ['git/bin/bash.exe', 'git/cmd/git.exe', 'git/usr/bin/bash.exe'])
      await access(join(resources, name))
  if (!windows) {
    const binary = join(resources, 'bin', 'kea-input')
    assert.equal(
      run('/usr/bin/lipo', ['-archs', binary]).trim(),
      target.endsWith('arm64') ? 'arm64' : 'x86_64',
    )
    if (host === target)
      assert.equal(
        JSON.parse(
          execFileSync(binary, [], {
            input: '{"action":"status"}',
            encoding: 'utf8',
            timeout: 15000,
          }),
        ).backend,
        'macOS',
      )
  }
  const arch = target.split('-')[1]
  for (const name of ['kea', 'ant']) {
    const file = join(resources, 'bin', name + (windows ? '.exe' : ''))
    await access(file)
    if (!windows)
      assert.equal(
        run('/usr/bin/lipo', ['-archs', file]).trim(),
        arch === 'arm64' ? 'arm64' : 'x86_64',
      )
    if (host === target) assert(run(file, ['--version']).trim())
  }
  console.log(
    'Verified install, executable architecture, production files and notices for ' + target,
  )
}

async function launch(exe) {
  const environment = { ...process.env, HOME: home, USERPROFILE: home, KEA_HOME: data }
  const child = spawn(
    exe,
    [
      ...(process.argv.includes('--dev') ? [join(import.meta.dirname, '..')] : []),
      '--user-data-dir=' + user,
      '--use-mock-keychain',
      '--remote-debugging-port=0',
      '--remote-debugging-address=127.0.0.1',
    ],
    { cwd: home, env: environment, stdio: 'ignore', windowsHide: true },
  )
  const closed = once(child, 'exit')
  async function cleanup() {
    if (child.exitCode === null && !child.signalCode) child.kill('SIGKILL')
    await closed
  }
  try {
    let port
    for (let i = 0; i < 200; i++) {
      if (child.exitCode !== null) throw Error('Kea exited before opening a window.')
      port = (await readFile(join(user, 'DevToolsActivePort'), 'utf8').catch(() => '')).split(
        '\n',
      )[0]
      if (port && /^\d+$/.test(port)) break
      await delay(100)
    }
    assert(port, 'No debugging endpoint for isolated app acceptance.')
    console.log('Connecting to disposable installation')
    // Attaching while Chromium is moving the sandboxed chat to its own
    // renderer can leave CDP looking at the pre-navigation frame tree.
    const endpoint = 'http://127.0.0.1:' + port
    let ready = false
    for (let i = 0; i < 200 && !ready; i++) {
      if (child.exitCode !== null) throw Error('Kea exited during startup.')
      const pages = await fetch(endpoint + '/json/list', { signal: AbortSignal.timeout(1500) })
        .then((r) => r.json())
        .catch(() => [])
      ready = pages.some(
        (p) =>
          p.type === 'page' &&
          (p.url.startsWith('kea://settings/connection/index.html') ||
            /^http:\/\/127\.0\.0\.1:\d+\/.*#/.test(p.url)),
      )
      await delay(ready ? 300 : 100)
    }
    assert(ready, 'Kea did not open the expected startup page.')
    const browser = await chromium.connectOverCDP(endpoint, { timeout: 20000 })
    const context = browser.contexts()[0]
    context.setDefaultTimeout(15000)
    const errors = []
    console.log('Connected to test browser', browser.contexts().length, context.pages().length)
    context.on('weberror', (e) => errors.push(e.error().name))
    async function page(pattern) {
      for (let i = 0; i < 200; i++) {
        const w = context.pages().find((p) => pattern.test(p.url()))
        if (w) {
          await w.waitForLoadState('domcontentloaded')
          return w
        }
        await delay(100)
      }
      throw Error('Kea window did not appear: ' + pattern.source)
    }
    return {
      page,
      async close() {
        try {
          await Promise.allSettled(context.pages().map((p) => p.close()))
          await browser.close().catch(() => {})
          for (let i = 0; i < 75 && child.exitCode === null; i++) await delay(100)
          assert.equal(child.exitCode, 0, 'Kea did not shut down normally.')
          assert.deepEqual(errors, [])
        } finally {
          await cleanup()
          await rm(join(user, 'DevToolsActivePort'), { force: true })
        }
      },
    }
  } catch (error) {
    await cleanup()
    throw error
  }
}

async function test(exe) {
  await mkdir(join(home, '.cc-switch'), { recursive: true })
  const key = randomBytes(32).toString('hex')
  let discovery = 0,
    calls = 0
  const server = createServer(async (req, res) => {
    assert(req.headers.authorization === 'Bearer ' + key, 'Bad fixture authentication.')
    if (req.method === 'GET' && req.url === '/v1/models') {
      discovery++
      res.setHeader('Content-Type', 'application/json')
      res.end(
        JSON.stringify({
          data: [
            { id: 'local-demo', context_length: 32768, max_output_tokens: 4096 },
            { id: 'second-model' },
          ],
        }),
      )
      return
    }
    assert.equal(req.url, '/v1/chat/completions')
    let raw = ''
    for await (const chunk of req) raw += chunk
    assert(!raw.includes(key))
    const body = JSON.parse(raw)
    assert.equal(body.model, 'local-demo')
    calls++
    await acceptance.reply(calls, body, res)
  })
  server.listen(0, '127.0.0.1')
  await once(server, 'listening')
  const api = 'http://127.0.0.1:' + server.address().port + '/v1'
  const testProfile = join(home, '.cc-switch/config.json')
  const entry = {
    name: 'Test connection',
    settingsConfig: { options: { baseURL: api, apiKey: key } },
  }
  await writeFile(
    testProfile,
    JSON.stringify({ apps: { opencode: { providers: { test: entry } } } }),
  )
  const original = await sha256(testProfile)
  try {
    const start = () => launch(exe)
    await acceptance.ui({
      start,
      user,
      data,
      api,
      key,
      home,
      calls: () => calls,
      discovery: () => discovery,
    })
    assert.equal(await sha256(testProfile), original)
  } finally {
    server.close()
    server.closeAllConnections()
  }
}
try {
  const dev = process.argv.includes('--dev')
  const exe = dev
    ? join(cache, 'electron', target, 'Electron.app/Contents/MacOS/Electron')
    : await install()
  if (!dev) await packaged(exe)
  if (host === target || (target === 'darwin-x64' && process.argv.includes('--rosetta')))
    await test(exe)
  else console.log('Skipped running a different CPU architecture.')
} finally {
  try {
    await remove?.()
  } finally {
    await rm(dir, { recursive: true, force: true, maxRetries: 6, retryDelay: 350 })
  }
}
