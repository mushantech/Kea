// Browser acceptance. All credentials, streams and files are ephemeral.
// Host operations only use temporary files, loopback and desktop status.
// No keyboard input, desktop captures, or real folder dialogs.
'use strict'
const { chromium } = require('playwright-core')
const conversations = require('./conversations.cjs')
const editors = require('./editors.cjs')
const projectFiles = require('./project-files.cjs')
const assert = require('node:assert/strict')
const crypto = require('node:crypto')
const { createServer } = require('node:http')
const { join, resolve } = require('node:path')
const { tmpdir } = require('node:os')
const fs = require('node:fs/promises')
const { spawn, execFile } = require('node:child_process')
const run = require('node:util').promisify(execFile)
const { once } = require('node:events')
const { createInterface } = require('node:readline')
const { setTimeout: sleep } = require('node:timers/promises')
const binary = resolve(process.env.KEA_TEST_BIN || 'target/debug/kea')
const capture = process.env.KEA_SCREENSHOTS
let release,
  finishQueue,
  calls = 0,
  browser,
  child,
  host,
  temp
const key = crypto.randomBytes(24).toString('hex')
const packet = (delta, finish_reason = null) => ({ choices: [{ index: 0, delta, finish_reason }] })
function chunk(res, data) {
  res.write('data: ' + (typeof data === 'string' ? data : JSON.stringify(data)) + '\n\n')
}
function answer(res, text) {
  chunk(res, packet({ content: text }, 'stop'))
  chunk(res, { choices: [], usage: { prompt_tokens: 1000, completion_tokens: 125 } })
  chunk(res, '[DONE]')
  res.end()
}
function tool(res, name, input) {
  const call = {
    type: 'function',
    id: 'tool-' + calls,
    index: 0,
    function: { name, arguments: JSON.stringify(input) },
  }
  chunk(res, packet({ tool_calls: [call] }, 'tool_calls'))
  chunk(res, { choices: [], usage: { prompt_tokens: 1000, completion_tokens: 125 } })
  chunk(res, '[DONE]')
  res.end()
}
let origin
const provider = createServer(async (req, res) => {
  try {
    if (req.url === '/local-proof') {
      res.end('local-network')
      return
    }
    assert.equal(req.headers.authorization, 'Bearer ' + key)
    if (req.method === 'GET' && req.url === '/v1/models') {
      res.setHeader('Content-Type', 'application/json')
      res.end(
        JSON.stringify({
          data: [
            { id: 'qwen3-4b' },
            {
              id: 'fixture-reasoner',
              context_length: 128000,
              max_output_tokens: 8192,
              cost: { input: 2, output: 8, cache_read: 0.5 },
            },
            { id: key },
          ],
        }),
      )
      return
    }
    assert.equal(req.url, '/v1/chat/completions')
    let data = ''
    req.setEncoding('utf8')
    for await (const chunk of req) data += chunk
    assert(!data.includes(key))
    const body = JSON.parse(data)
    assert(body.stream)
    const desktop = body.tools?.some((t) => t.function.name === 'computer')
    res.setHeader('Content-Type', 'text/event-stream')
    calls++
    if (calls === 1) {
      assert(!desktop)
      chunk(res, packet({ content: 'First visible fragment' }))
      await new Promise((r) => {
        release = r
      })
      answer(res, ' · second fragment')
    } else if (calls === 2) {
      chunk(res, packet({ content: 'In progress…' }))
    } else if (calls === 3) {
      assert(desktop)
      assert.equal(body.model, 'fixture-reasoner')
      assert.equal(body.reasoning_effort, 'high')
      tool(res, 'bash', {
        script:
          'set -eu\ncat "' +
          join(temp, 'proof') +
          '"\n/usr/bin/curl -fsS ' +
          origin +
          '/local-proof',
      })
    } else if (calls === 4) {
      const output = JSON.parse(body.messages.at(-1).content)
      assert.equal(output.stdout, 'host-file\nlocal-network')
      tool(res, 'computer', { action: 'status' })
    } else if (calls === 5) {
      const status = JSON.parse(body.messages.at(-1).content)
      assert.equal(status.backend, process.platform === 'darwin' ? 'macOS' : 'X11')
      assert.equal(typeof status.input, 'boolean')
      assert.equal(typeof status.screen, 'boolean')
      assert(!status.jpeg)
      answer(
        res,
        '**Verified**\n\n- Read the fixture\n- Contacted loopback\n\n\x60\x60\x60sh\nprintf "hello"\n\x60\x60\x60',
      )
    } else if (calls === 6) {
      assert(!desktop)
      tool(res, 'bash', {
        script: 'if cat "' + join(temp, 'proof') + '" 2>/dev/null; then exit 1; fi; echo isolated',
      })
    } else if (calls === 7) {
      const output = JSON.parse(body.messages.at(-1).content)
      assert.equal(output.stdout.trim(), 'isolated')
      answer(res, 'Back in the sandbox.')
    } else if (calls === 8) {
      assert(!desktop)
      assert(!data.includes('First visible fragment'))
      tool(res, 'bash', { script: 'printf verified > folder-test.txt' })
    } else if (calls === 9) {
      assert.equal(JSON.parse(body.messages.at(-1).content).exitCode, 0)
      answer(res, projectFiles.answer)
    } else if (calls === 10) {
      assert(!desktop)
      answer(res, 'Personal chat works.')
    } else if (body.messages.at(-1).content === 'Write the test receipt') {
      tool(res, 'bash', { script: 'printf verified > review.txt' })
    } else if (!body.tools && body.messages[0].content.includes('single proposed local action')) {
      assert.equal(body.model, 'qwen3-4b')
      assert.equal(
        JSON.parse(JSON.parse(body.messages.at(-1).content).proposal.function.arguments).script,
        'printf verified > review.txt',
      )
      answer(res, JSON.stringify({ decision: 'approve', reason: 'Requested test file.' }))
    } else if (
      body.messages.at(-1).role === 'tool' &&
      body.messages.at(-2)?.tool_calls?.[0]?.function.arguments.includes('review.txt')
    ) {
      assert.equal(body.model, 'fixture-reasoner')
      assert.equal(JSON.parse(body.messages.at(-1).content).exitCode, 0)
      answer(res, 'Review receipt saved.')
    } else if (body.messages.at(-1).content === 'Already confirmed') {
      assert(desktop)
      answer(res, 'Same permissions.')
    } else if (body.messages.at(-1).content === 'Keep working here') {
      assert(desktop)
      assert.equal(body.messages.at(-2).role, 'assistant')
      assert.match(body.messages.at(-2).content, /ready/)
      answer(res, 'Steered exactly once.')
    } else if (body.messages.at(-1).content === 'Hold for a follow-up') {
      chunk(res, packet({ content: 'Waiting for follow-up' }))
      await new Promise((resolve) => {
        finishQueue = resolve
      })
      answer(res, ' · ready')
    } else if (body.messages.at(-1).content === 'Run this once') {
      answer(res, 'Processed the follow-up')
    } else {
      await conversations.reply(body, res, answer, tool)
    }
  } catch (e) {
    console.error('Provider assertion failed at request', calls, e.name)
    process.exitCode = 1
    res.destroy()
  }
})
const errors = []
const expectedErrors = []
async function shot(page, name) {
  if (capture) await page.screenshot({ path: join(capture, name + '.png') })
}
async function test() {
  temp = await fs.mkdtemp(join(tmpdir(), 'kea-browser-test-'))
  await fs.writeFile(join(temp, 'proof'), 'host-file\n', { mode: 0o600 })
  provider.listen(0, '127.0.0.1')
  await once(provider, 'listening')
  origin = 'http://127.0.0.1:' + provider.address().port
  const env = { ...process.env, KEA_HOME: join(temp, 'profile') }
  env.TEST_LOCAL_KEY = key
  const { stdout: cfg } = await run(
    binary,
    ['--json', 'init', '--provider', 'chat', '--base-url', origin, '--key-env', 'TEST_LOCAL_KEY'],
    { env, encoding: 'utf8' },
  )
  assert.equal(JSON.parse(cfg).model, 'qwen3-4b')
  assert(!cfg.includes(key))
  child = spawn(binary, ['--json', 'web', '--no-open'], { env, stdio: ['ignore', 'pipe', 'pipe'] })
  child.stderr.on('data', (data) => {
    if (String(data).includes(key)) errors.push('credential in log')
  })
  const [first] = await once(createInterface({ input: child.stdout }), 'line')
  host = JSON.parse(first).url
  assert.match(host, /^http:\/\/127\.0\.0\.1:\d+\/$/)
  assert.equal((await fetch(host + 'api/stream')).status, 403)
  assert.equal(
    (
      await fetch(host + 'api/action', {
        method: 'POST',
        headers: { origin: 'https://external.invalid' },
      })
    ).status,
    403,
  )
  assert.equal((await fetch(host + 'ui/.git/config')).status, 404)
  const link = join(temp, 'profile', 'ui', 'intruder.js')
  await fs.symlink(join(temp, 'proof'), link)
  assert.equal((await fetch(host + 'ui/intruder.js')).status, 404)
  await fs.unlink(link)
  const big = join(temp, 'profile', 'ui', 'large.bin')
  await fs.writeFile(big, Buffer.from([87]))
  await fs.truncate(big, 17 * 1024 * 1024)
  const bytes = await (await fetch(host + 'ui/large.bin')).arrayBuffer()
  assert.equal(bytes.byteLength, 17 * 1024 * 1024)
  assert.equal(new Uint8Array(bytes)[0], 87)
  await fs.unlink(big)
  browser = await chromium.launch({ executablePath: process.env.KEA_CHROMIUM, headless: true })
  await require('./settings.cjs')(browser)
  const page = await browser.newPage({
    viewport: { width: 1280, height: 810 },
    colorScheme: 'light',
    reducedMotion: 'reduce',
  })
  page.on('pageerror', (e) => {
    errors.push(e.message)
    console.error(e.message.slice(0, 140))
  })
  page.on('console', (m) => {
    if (m.type() === 'error') {
      if (
        expectedErrors.length &&
        m.location().url.startsWith(host + 'api/') &&
        m
          .text()
          .startsWith(
            'Failed to load resource: the server responded with a status of ' + expectedErrors[0],
          )
      ) {
        expectedErrors.shift()
        return
      }
      errors.push(m.text())
      console.error(m.text().slice(0, 140))
    }
  })
  page.setDefaultTimeout(6500)
  const frame = page.frameLocator('iframe')
  const prompt = frame.locator('#input')
  async function ready() {
    await frame.locator('#access:enabled').waitFor()
    await frame.locator('#input:enabled').waitFor()
  }
  async function send(text) {
    await prompt.fill(text)
    await prompt.press('Enter')
  }
  async function pick(name, id) {
    await frame.locator('#' + name + ':enabled').click()
    if (name === 'access' && ['full', 'approve'].includes(id))
      page.once('dialog', (d) => d.accept())
    await frame.locator('#items [data-id="' + id + '"]').click()
  }
  // Fail the index twice before the first frame exists. Advance the
  // heartbeat deadline later without sleeping through three missed beats.
  await page.addInitScript(() => {
    if (window !== top || location.pathname !== '/' || sessionStorage.getItem('recovery-tested'))
      return
    sessionStorage.setItem('recovery-tested', '1')
    const fetch = window.fetch
    const timeout = window.setTimeout
    const net = (window.networkTest = { reads: 0, streams: 0, closed: 0, writes: 0 })
    window.fetch = async (url, options) => {
      if (url === '/api/sessions') {
        if (options?.method === 'POST') net.writes++
        else if (++net.reads === 1) throw new TypeError('Local service offline')
        else if (net.reads === 2) return new Response('{}', { status: 503 })
      }
      if (url === '/api/stream/default') {
        net.streams++
        options.signal.addEventListener('abort', () => net.closed++, { once: true })
      }
      return fetch(url, options)
    }
    window.setTimeout = (fn, ms, ...args) => {
      if (ms === 45000) net.missHeartbeats = fn
      return timeout(fn, ms, ...args)
    }
  })
  await page.goto(host)
  await page.locator('#notice').filter({ hasText: 'Connecting to Kea' }).waitFor()
  await ready()
  const initialNetwork = await page.evaluate(() => ({
    reads: networkTest.reads,
    writes: networkTest.writes,
  }))
  assert(initialNetwork.reads >= 3)
  assert.equal(initialNetwork.writes, 0)
  assert(!JSON.stringify(await page.content()).includes(key))
  async function belowInput() {
    await frame.locator('#toolbar').waitFor()
    await projectFiles.alignment(frame)
    const field = await frame.locator('#composer').boundingBox()
    for (const key of ['folder', 'meter', 'model', 'access', 'effort', 'work']) {
      const rect = await frame.locator('#' + key).boundingBox()
      assert(rect.y >= field.y + field.height - 1, key + ' placed above input')
      assert(
        rect.x >= 0 && rect.x + rect.width <= page.viewportSize().width,
        key + ' outside viewport',
      )
    }
  }
  await belowInput()
  await shot(page, 'welcome')
  await frame.locator('#settings').click()
  await frame.locator('#chat-settings:modal').waitFor()
  await frame.locator('#settings-close').click()
  await frame.locator('#chat-settings').waitFor({ state: 'hidden' })
  await frame.locator('#access').click()
  await shot(page, 'permissions')
  await page.keyboard.press('Escape')
  await page.setViewportSize({ width: 320, height: 640 })
  await belowInput()
  await shot(page, 'mobile')
  await frame.locator('#expand').click()
  await frame.locator('#side').waitFor()
  await frame.locator('#collapse').click()
  await frame.locator('#side').waitFor({ state: 'hidden' })
  assert(await frame.locator('body').evaluate((b) => b.scrollWidth <= 320))
  assert(await page.locator('body').evaluate((b) => b.scrollWidth <= 320))
  await page.setViewportSize({ width: 1140, height: 780 })
  // Lose the acknowledgment after the server accepted the first send.
  // The retry must use the identical ID without dispatching another turn.
  await page.evaluate(() => {
    const send = window.fetch
    window.acks = []
    window.fetch = async (url, opts) => {
      const res = await send(url, opts)
      if (
        url === '/api/action/default' &&
        opts?.method === 'POST' &&
        JSON.parse(opts.body).kind === 'send'
      ) {
        window.acks.push({ id: JSON.parse(opts.body).id, status: res.status })
        if (window.acks.length === 1) throw new TypeError('Test connection dropped after commit')
        window.fetch = send
      }
      return res
    }
  })
  const submit = page.waitForRequest(
    (req) => req.method() === 'POST' && req.url() === host + 'api/action/default',
  )
  await send('第一条消息')
  const request = (await submit).postDataJSON()
  await frame.getByText('First visible fragment').waitFor()
  await frame.locator('#stop').waitFor()
  await page.waitForFunction(() => window.acks.length === 2)
  const acks = await page.evaluate(() => window.acks)
  assert(acks.every((r) => r.id === request.id && r.status >= 200 && r.status < 300))
  assert.equal(calls, 1)
  await prompt.fill('Queued while running')
  await frame.locator('#enqueue').click()
  await frame.locator('#outbox').getByText('Queued while running').waitFor()
  assert.equal(await prompt.inputValue(), '')
  await prompt.fill('下一条草稿')
  await sleep(110)
  await shot(page, 'streaming')
  await page.evaluate(() => networkTest.missHeartbeats())
  await page.waitForFunction(() => networkTest.closed === 1 && networkTest.streams === 2)
  await readyWhenRunning()
  await frame.locator('#outbox').getByText('Resume', { exact: true }).waitFor()
  assert.equal(await prompt.inputValue(), '下一条草稿')
  assert.equal(await frame.locator('.user').count(), 1)
  assert.equal(calls, 1)
  assert.equal(await frame.locator('#redirect').count(), 0)
  assert.equal(await prompt.inputValue(), '下一条草稿')
  assert.equal(calls, 1)
  await belowInput()
  await frame.locator('#new').click()
  await frame.locator('.chat:not([data-id="default"]).selected').waitFor()
  await ready()
  assert.equal(await prompt.inputValue(), '')
  assert.equal(await frame.locator('.user').count(), 0)
  assert(await frame.locator('#outbox').isHidden())
  await prompt.fill('Draft for a separate session')
  await frame.locator('.chat[data-id="default"] .chat-link').click()
  await readyWhenRunning()
  assert.equal(await prompt.inputValue(), '下一条草稿')
  await frame.locator('#outbox').getByText('Queued while running').waitFor()
  await page.reload()
  await readyWhenRunning()
  async function readyWhenRunning() {
    await frame.locator('#input:enabled').waitFor()
    await frame.getByText('First visible fragment').waitFor()
  }
  assert.equal(await prompt.inputValue(), '下一条草稿')
  await frame.locator('#outbox').getByText('Queued while running').waitFor()
  await frame.locator('#outbox').getByText('Resume', { exact: true }).waitFor()
  assert.equal(calls, 1)
  release()
  await frame.getByText('First visible fragment · second fragment').waitFor()
  await ready()
  assert.equal(await prompt.inputValue(), '下一条草稿')
  const journal = JSON.parse(
    await fs.readFile(join(temp, 'profile', 'sessions', 'default', 'state.json'), 'utf8'),
  )
  assert.equal(journal.entries[0].id, request.id)
  assert.equal(journal.entries[0].status, 'answered')
  assert.equal(calls, 1)
  await frame.locator('#outbox').getByText('Remove', { exact: true }).click()
  assert(await frame.locator('#outbox').isHidden())
  await send('cancel this request')
  await frame.getByText('In progress…').waitFor()
  await frame.locator('#stop').click()
  await frame.locator('#conversation .error').waitFor()
  await ready()
  assert.equal(await prompt.inputValue(), 'cancel this request')
  await pick('model', 'fixture-reasoner')
  await frame.locator('#model').getByText('fixture-reasoner').waitFor()
  await frame.locator('#meter-count').getByText(/128k/).waitFor()
  assert.equal(await frame.locator('#limit').inputValue(), '128000')
  assert(await frame.locator('#limit').isDisabled())
  await pick('effort', 'high')
  await pick('access', 'full')
  await frame.locator('#access[data-mode=full]').waitFor()
  await send('Read our temporary fixture and check the local test endpoint.')
  await frame.getByText('Verified', { exact: true }).waitFor({ timeout: 52000 })
  await frame.locator('.byline').getByText('≈$0.009', { exact: true }).waitFor()
  await frame.locator('#meter').click()
  assert.equal(await frame.locator('#estimatedTotal').textContent(), '≈$0.009')
  assert.match(await frame.locator('#activeRates').textContent(), /8,192 max output/)
  await frame.locator('#meterClose').click()
  await frame.locator('.bash-group > summary').first().click()
  await frame.locator('.bash-group > details > summary').first().click()
  await frame
    .locator('.bash-group > details[open]')
    .getByText(/host-file/)
    .waitFor()
  await shot(page, 'full')
  await pick('access', 'sandbox')
  await frame.locator('#access[data-mode=sandbox]').waitFor()
  await send('Check isolation')
  await frame.getByText('Back in the sandbox.').waitFor()
  await page.reload()
  await ready()
  assert.equal(await prompt.inputValue(), '')
  assert.equal(await frame.locator('.user').count(), 4)
  assert.equal(calls, 7)
  assert.equal(await frame.locator('#limit').inputValue(), '128000')
  await frame.locator('.chat:not([data-id="default"]) .chat-link').click()
  await frame.locator('.chat:not([data-id="default"]).selected').waitFor()
  await ready()
  assert.equal(await prompt.inputValue(), 'Draft for a separate session')
  const project = join(temp, 'Orchard Studio')
  await fs.mkdir(project)
  await projectFiles.prepare(project)
  let selected = null
  // Substitute the OS chooser only. Session creation, binding, persistence
  // and Bash all run against the real server and filesystem.
  await page.route('**/api/folder', (route) => route.fulfill({ json: { path: selected } }))
  await frame.locator('#folder').click()
  await frame.locator('#folder:enabled').waitFor()
  assert.equal(await prompt.inputValue(), 'Draft for a separate session')
  selected = project
  await frame.locator('#folder').click()
  await frame.locator('#project').getByText('Orchard Studio').waitFor()
  await ready()
  assert.equal(await prompt.inputValue(), 'Draft for a separate session')
  await send('Check the project folder')
  await frame.getByText('Project verified').waitFor()
  await ready()
  assert.equal(await fs.readFile(join(project, 'folder-test.txt'), 'utf8'), 'verified')
  await projectFiles.exercise({ page, frame, ready, shot, project, expectedErrors })
  await frame.locator('#voice').waitFor()
  await frame.locator('#meter').click()
  await frame.locator('#meter-context').waitFor()
  await shot(page, 'usage-editor')
  await editors.layout(page, frame, '#meter-dialog', 'usage', shot)
  await frame.locator('#meter-context').click()
  await frame
    .locator('#memoryStatus')
    .getByText(/next message/)
    .waitFor()
  await frame.locator('#closeMemory').click()
  await frame.locator('#meter').click()
  await frame.locator('#editMemory').click()
  await frame.locator('#memory:modal #discard').click()
  await frame.locator('#browse').click()
  await frame.locator('#browse:enabled').waitFor()
  assert.equal(await frame.locator('#projects .chat').count(), 1)
  await frame.locator('#actions').click()
  await frame.locator('#rename').click()
  await frame.locator('#name').fill('Release checklist')
  await shot(page, 'rename-editor')
  await editors.layout(page, frame, '#editor', 'rename', shot)
  await frame.locator('#name').press('Enter')
  await frame.getByText('Release checklist', { exact: true }).first().waitFor()
  await frame.locator('#projects [aria-label="New chat in Orchard Studio"]').click()
  await frame.locator('#projects .chat').nth(1).waitFor()
  await ready()
  await frame.locator('#session').getByText('New chat').waitFor()
  await belowInput()
  await shot(page, 'project')
  assert.equal(await frame.locator('.user').count(), 0)
  assert.equal(await frame.locator('#access').getAttribute('data-mode'), 'sandbox')
  await prompt.fill('Another project draft')
  await frame.locator('#actions').click()
  await frame.locator('#hide').click()
  await frame.locator('#archive #count').getByText('1').waitFor()
  await ready()
  await frame.locator('#archive').click()
  await frame.locator('#old button').click()
  await frame.locator('#projects .chat').nth(1).waitFor()
  await ready()
  assert.equal(await prompt.inputValue(), 'Another project draft')
  await page.reload()
  await ready()
  assert.equal(await prompt.inputValue(), 'Another project draft')
  await frame.locator('#searchOpen').click()
  await frame.locator('#search').fill('release')
  assert.equal(await frame.locator('.chat').count(), 1)
  await frame.locator('#search').press('Enter')
  await frame.getByText('Project verified').waitFor()
  await page.emulateMedia({ colorScheme: 'dark' })
  await belowInput()
  await shot(page, 'night')
  await page.emulateMedia({ colorScheme: 'light' })
  const ui = join(temp, 'profile', 'ui')
  const css = join(ui, 'style.css')
  assert.equal(
    await frame.locator('.brand img').evaluate((el) => new URL(el.src).pathname),
    '/builtin/kea.svg',
  )
  await fs.copyFile(join(ui, 'kea-coral.svg'), join(ui, 'kea.svg'))
  await fs.appendFile(css, '\nbody { --personal-preview: yes; }')
  await page.locator('#update:visible').waitFor({ timeout: 8500 })
  await prompt.fill('Keep my draft through UI changes')
  await page.locator('#refresh').click()
  await page.waitForLoadState('domcontentloaded')
  await frame.locator('.brand img[src="kea.svg"]').waitFor()
  await ready()
  assert.equal(await prompt.inputValue(), 'Keep my draft through UI changes')
  await prompt.fill('')
  await ready()
  assert.equal(
    await frame
      .locator('body')
      .evaluate((el) => getComputedStyle(el).getPropertyValue('--personal-preview').trim()),
    'yes',
  )
  assert.equal(
    await frame.locator('.brand img').evaluate((el) => new URL(el.src).pathname),
    '/ui/kea.svg',
  )
  assert.equal(await page.locator('link[rel=icon]').getAttribute('href'), '/ui/kea.svg')
  assert.match(await (await fetch(host + 'ui/kea.svg')).text(), /golden macaw/)
  assert.equal(
    await frame.locator('.brand img').evaluate((el) => el.decode().then(() => el.naturalWidth > 0)),
    true,
  )
  const childFrame = page.frames().find((f) => f !== page.mainFrame())
  assert.equal(
    await childFrame.evaluate(() => {
      try {
        return !!parent.document.body
      } catch {
        return false
      }
    }),
    false,
  )
  await childFrame.evaluate(() => parent.postMessage({ kind: 'access', access: 'full' }, '*'))
  await sleep(80)
  assert.equal(await frame.locator('#access').getAttribute('data-mode'), 'sandbox')
  await send('Reply via customized frontend')
  await frame.getByText('Personal chat works.').waitFor()
  await ready()
  await pick('access', 'full')
  await frame.locator('#access[data-mode=full]').waitFor()
  const unexpected = []
  const dismiss = (d) => {
    unexpected.push(d.type())
    return d.dismiss()
  }
  page.on('dialog', dismiss)
  await send('Already confirmed')
  await frame.getByText('Same permissions.').waitFor()
  await ready()
  await send('Hold for a follow-up')
  await frame.getByText('Waiting for follow-up').waitFor()
  await prompt.fill('Keep working here')
  await frame.locator('#steer').click()
  await frame
    .locator('.user.steer')
    .getByText('Keep working here')
    .or(frame.locator('.user.steer').filter({ hasText: 'Keep working here' }))
    .first()
    .waitFor()
  assert.equal(await prompt.inputValue(), '')
  assert.equal(await frame.locator('dialog[open]').count(), 0)
  await prompt.fill('Still my draft')
  await Promise.all([page.waitForEvent('load'), frame.locator('#refreshUI').click()])
  await frame.locator('.user.steer').waitFor()
  assert.equal(await prompt.inputValue(), 'Still my draft')
  finishQueue()
  await frame.getByText('Steered exactly once.').waitFor()
  await ready()
  assert.equal(await frame.locator('.steer').count(), 1)
  assert.equal(await prompt.inputValue(), 'Still my draft')
  assert.deepEqual(unexpected, [])
  assert.equal(calls, 13)
  await send('Hold for a follow-up')
  await frame.getByText('Waiting for follow-up', { exact: true }).last().waitFor()
  await prompt.fill('Run this once')
  await frame.locator('#enqueue').click()
  await frame.locator('#outbox').getByText('Run this once').waitFor()
  // Let the original user gesture expire before a long task drains its queue.
  await page.waitForFunction(() => !navigator.userActivation.isActive, null, { timeout: 10000 })
  finishQueue()
  await frame.getByText('Processed the follow-up').waitFor()
  await ready()
  assert.deepEqual(unexpected, [])
  page.off('dialog', dismiss)
  await pick('access', 'approve')
  await frame.locator('#access[data-mode=approve]').waitFor()
  page.on('dialog', dismiss)
  await send('Write the test receipt')
  await frame.getByText('Review receipt saved.').waitFor()
  await ready()
  await frame.locator('#meter').click()
  assert.match(await frame.locator('#estimateNote').innerText(), /1 permission review/)
  await frame.locator('#meterClose').click()
  assert.deepEqual(unexpected, [])
  page.off('dialog', dismiss)
  await prompt.fill('')
  await frame.locator('#private').click()
  const mascot = frame.locator('#welcome img')
  await mascot.waitFor()
  await ready()
  await belowInput()
  assert.equal(
    await mascot.evaluate(async (img) => {
      await img.decode()
      return new URL(img.src).pathname
    }),
    '/ui/kea.svg',
  )
  await shot(page, 'coral')
  await conversations.exercise({ page, frame, prompt, ready, send, shot, key, expectedErrors })
  await page.goto(host + '?builtin')
  assert.equal(
    await frame.locator('.brand img').evaluate((el) => new URL(el.src).pathname),
    '/builtin/kea.svg',
  )
  await ready()
  assert.equal(
    await frame
      .locator('body')
      .evaluate((el) => getComputedStyle(el).getPropertyValue('--personal-preview').trim()),
    '',
  )
  await frame.locator('#private').click()
  await frame.locator('#welcome img').waitFor()
  await ready()
  const previousCalls = calls
  await send('Hold for a follow-up')
  await frame.getByText('Waiting for follow-up').waitFor()
  await prompt.fill('Run this once')
  await frame.locator('#enqueue').click()
  await frame.locator('#outbox').getByText('Run this once').waitFor()
  await prompt.fill('Unsent text during the follow-up')
  finishQueue()
  await frame.getByText('Processed the follow-up').waitFor()
  await ready()
  await page.reload()
  await ready()
  assert.equal(await prompt.inputValue(), 'Unsent text during the follow-up')
  assert(await frame.locator('#outbox').isHidden())
  assert.equal(calls, previousCalls + 2)
  await page.goto(host + 'ui/index.html')
  await page.locator('#model:enabled').waitFor()
  assert(await page.evaluate(() => window.kea.preview))
  await projectFiles.alignment(page)
  await page.locator('#theme-switch').click()
  await page.locator('html[data-theme=dark]').waitFor()
  await page.locator('#model').click()
  await page.locator('#items [data-id="Model"]').waitFor()
  await page.keyboard.press('Escape')
  assert.equal(errors.length, 0)
  console.log(
    'PASS browser · offline startup · lost acknowledgment · missed heartbeats · model discovery · streamed partial reply · refresh and draft · cancellation · permission switch, host + isolated tools · desktop status · folder + session switch · archive/restore · personal UI · recovery',
  )
}
test()
  .catch((e) => {
    console.error(
      e.message.slice(0, 540),
      e.stack
        ?.split('\n')
        .filter((s) => s.includes('.cjs:'))
        .slice(-3),
    )
    process.exitCode = 1
  })
  .finally(async () => {
    conversations.resume()
    finishQueue?.()
    release?.()
    await browser?.close()
    if (child && child.exitCode === null) {
      child.kill('SIGINT')
      await Promise.race([
        once(child, 'exit'),
        sleep(2500).then(() => {
          if (child.exitCode === null) child.kill('SIGKILL')
        }),
      ])
    }
    provider.closeAllConnections()
    provider.close()
    if (temp) await fs.rm(temp, { recursive: true, force: true })
  })
