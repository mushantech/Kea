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
  if (windows) {
    environment.APPDATA = join(home, 'AppData', 'Roaming')
    environment.LOCALAPPDATA = join(home, 'AppData', 'Local')
    for (const path of [environment.APPDATA, environment.LOCALAPPDATA])
      await mkdir(path, { recursive: true })
  }
  // Hosted Windows runners have no GPU. Collect only known diagnostic codes
  // from this isolated test process, never application output or provider data.
  const diagnostics = new Set()
  const observe = (chunk) => {
    const matches = String(chunk).match(
      /\b(?:ERR_[A-Z0-9_]+|E[A-Z]{3,20}|(?:Type|Reference|Syntax|Range)Error|Failed to initialize Kea|DevTools listening|GPU process exited|FATAL|ASAR Integrity Violation|UnhandledPromiseRejectionWarning|[A-Za-z0-9_-]+\.mjs:\d+:\d+)\b/g,
    )
    if (matches) for (const code of matches) diagnostics.add(code)
  }
  const child = spawn(
    exe,
    [
      ...(process.argv.includes('--dev') ? [join(import.meta.dirname, '..')] : []),
      ...(windows ? ['--disable-gpu', '--enable-logging=stderr'] : []),
      '--user-data-dir=' + user,
      '--use-mock-keychain',
      '--remote-debugging-port=0',
      '--remote-debugging-address=127.0.0.1',
    ],
    { cwd: home, env: environment, stdio: ['ignore', 'pipe', 'pipe'], windowsHide: true },
  )
  child.stderr.on('data', observe)
  child.stdout.on('data', observe)
  const closed = once(child, 'exit')
  async function cleanup() {
    if (child.exitCode === null && !child.signalCode) child.kill('SIGKILL')
    await closed
  }
  try {
    let port
    for (let i = 0; i < 200; i++) {
      if (child.exitCode !== null) throw Error('Kea exited before opening a window.')
      port = (await readFile(join(user, 'DevToolsActivePort'), 'utf8').catch(() => ''))
        .split('\n')[0]
        .trim()
      if (port && /^\d+$/.test(port)) break
      await delay(100)
    }
    assert(/^\d+$/.test(port), 'No debugging endpoint for isolated app acceptance.')
    console.log('Connecting to disposable installation')
    // Attaching while Chromium is moving the sandboxed chat to its own
    // renderer can leave CDP looking at the pre-navigation frame tree.
    const endpoint = 'http://127.0.0.1:' + port
    let ready = false
    const start = Date.now()
    while (!ready && Date.now() - start < 35000) {
      if (child.exitCode !== null) throw Error('Kea exited during startup.')
      const pages = await fetch(endpoint + '/json/list', {
        signal: AbortSignal.timeout(4000),
        headers: { connection: 'close' },
      })
        .then((r) => r.json())
        .catch((err) => {
          diagnostics.add(err.cause?.code || err.name)
          return []
        })
      for (const page of pages)
        diagnostics.add(page.type + '/' + page.url.split(':')[0].slice(0, 8))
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
      crashService() {
        // The test owns this freshly spawned app and its child. Never search
        // by process name alone or issue a system-wide termination.
        const root = process.argv.includes('--dev')
          ? join(cache, 'runtime', target)
          : windows
            ? join(dirname(exe), 'resources')
            : join(dirname(exe), '../Resources')
        const expected = join(root, 'bin', windows ? 'kea.exe' : 'kea')
        let rows
        if (windows) {
          const script =
            'Get-CimInstance Win32_Process -Filter "ParentProcessId = ' +
            child.pid +
            '" | Where-Object { $_.Name -ieq "kea.exe" } | ForEach-Object { [string]$_.ProcessId+" "+$_.ExecutablePath }'
          rows = run('powershell.exe', ['-NonInteractive', '-NoProfile', '-Command', script])
        } else
          rows = run('/bin/ps', ['-Ao', 'pid=,ppid=,comm='])
            .split('\n')
            .map((s) => s.trim().match(/^(\d+)\s+(\d+)\s+(.+)$/))
            .filter((row) => row && +row[2] === child.pid && row[3].endsWith('/bin/kea'))
            .map((row) => row[1] + ' ' + row[3])
            .join('\n')
        const normalized = (name) =>
          windows ? name.toLowerCase() : name.replace(/^\/var\//, '/private/var/')
        const matches = rows
          .trim()
          .split(/\r?\n/)
          .map((line) => line.match(/^(\d+)\s+(.+)$/))
          // Windows Electron renderers have the same process name as the
          // worker. Only the exact resources/bin executable belongs here.
          .filter((row) => row && normalized(row[2]) === normalized(expected))
        assert.equal(
          matches.length,
          1,
          'Expected one isolated service at the installed worker path.',
        )
        const [, pid] = matches[0]
        assert(child.exitCode === null)
        process.kill(Number(pid), 'SIGKILL')
      },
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
    console.log('App diagnostics', [...diagnostics].slice(0, 40))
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
    if (req.url === '/board') {
      assert(!req.headers.authorization && !req.headers.cookie)
      res.setHeader('Content-Type', 'text/html; charset=utf-8')
      res.end(`<!doctype html><meta charset="utf-8">
        <div id="sample"></div>
        <template>
          <label>Reference <input type="text"></label>
          <label><input type="checkbox">Priority</label>
          <button>Confirm</button><p>Waiting</p>
        </template>
        <script>
          const form=document.querySelector('#sample').attachShadow({mode:'open'})
          form.append(document.querySelector('template').content.cloneNode(true))
          const [field,box]=form.querySelectorAll('input')
          let count=0
          form.querySelector('button').onclick=()=>{
            count++
            const ok = count===1 && field.value==='Test 蓝鹦鹉' && box.checked &&
              !window.keaDesktop && !window.require && !window.process
            form.querySelector('p').textContent=ok?'Confirmed once':'Failed'
          }
        </script>`)
      return
    }
    if (req.url === '/favicon.ico') {
      res.writeHead(204).end()
      return
    }
    assert(req.headers.authorization === 'Bearer ' + key, 'Bad fixture authentication.')
    if (req.method === 'GET' && req.url === '/v1/models') {
      discovery++
      res.setHeader('Content-Type', 'application/json')
      res.end(
        JSON.stringify({
          data: [
            { id: 'local-demo', context_length: 32768, max_output_tokens: 4096 },
            { id: 'second-model' },
            { id: 'gpt-6.3-astra' },
            { id: 'partial-model', context_length: 64000 },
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
    await acceptance.reply(calls, body, res, new URL('/board', api).href)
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
