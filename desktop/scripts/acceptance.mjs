import assert from 'node:assert/strict'
import { readFile } from 'node:fs/promises'
import { join } from 'node:path'
const chat = /^http:\/\/127\.0\.0\.1:\d+\//
const settings = /^kea:\/\/settings\/connection\/index\.html/
async function capture(page, name) {
  if (process.env.KEA_SCREENSHOTS)
    await page.screenshot({ scale: 'css', path: join(process.env.KEA_SCREENSHOTS, name + '.png') })
}
function packet(delta, finish_reason = null) {
  return 'data: ' + JSON.stringify({ choices: [{ index: 0, delta, finish_reason }] }) + '\n\n'
}
function answer(res, content) {
  res.end(packet({ content }, 'stop') + 'data: [DONE]\n\n')
}
function reply(i, body, res, board) {
  res.setHeader('Content-Type', 'text/event-stream')
  if (i === 1) return res.end(packet({ content: 'First attempt' }))
  if (i === 2) return answer(res, 'Welcome back.')
  const command = (name, data) => {
    const call = {
      type: 'function',
      id: 'fixture-' + i,
      index: 0,
      function: { name, arguments: JSON.stringify(data) },
    }
    res.end(packet({ tool_calls: [call] }, 'tool_calls') + 'data: [DONE]\n\n')
  }
  const check = (decision, reason) => {
    assert(!body.tools)
    assert.equal(body.messages.length, 2)
    const review = JSON.parse(body.messages.at(-1).content)
    assert.equal(Boolean(review.proposal), decision === 'approve')
    answer(
      res,
      JSON.stringify({
        decision,
        reason,
        ...(decision === 'continue' && { requirement: 'Bash, Git and desktop status' }),
      }),
    )
  }
  if (i === 3) {
    assert(body.tools.some((t) => t.function.name === 'computer'))
    return command('bash', {
      script:
        'set -eu\ntest -n "$BASH_VERSION"\ntest -f "$KEA_UI/API.md"\ngit --version\nprintf "Bash is ready" ',
    })
  }
  if (i === 4) return check('approve', 'Relevant local status check.')
  if (i === 5) {
    const result = JSON.parse(body.messages.at(-1).content)
    assert.equal(result.exitCode, 0)
    assert.match(result.stdout, /git version/)
    assert.match(result.stdout, /Bash is ready/)
    return command('computer', { action: 'status' })
  }
  if (i === 6) {
    const status = JSON.parse(body.messages.at(-1).content)
    assert.equal(status.backend, process.platform === 'win32' ? 'Windows' : 'macOS')
    assert(!status.jpeg)
    assert.equal(status.backgroundWeb, true)
    assert(Number.isFinite(status.elapsedMs))
    return answer(res, 'System status checked.')
  }
  if (i === 7) return check('continue', 'Summarize the test result.')
  if (i === 8) return answer(res, 'Bash and Git verified.')
  if (i === 9) return check('complete', 'Local tools have been verified.')
  if (i === 10) {
    const tool = body.tools.find((item) => item.function.name === 'computer')
    assert(tool.function.parameters.properties.action.enum.includes('browse'))
    return command('computer', { action: 'browse', value: board })
  }
  if (i === 11 || i === 13) {
    const record = JSON.parse(body.messages[1].content)
    const plan = JSON.parse(record.proposal.function.arguments)
    if (i === 13) {
      assert.equal(plan.action, 'batch')
      assert.equal(plan.steps.length, 3)
      assert.equal(plan.capture, true)
    }
    return check('approve', 'Authorized sample form.')
  }
  if (i === 12) {
    const page = JSON.parse(body.messages.at(-1).content)
    assert.equal(page.window, 'web')
    assert.equal(page.controls.length, 3)
    assert(!page.jpeg)
    const [field, option, button] = page.controls
    return command('computer', {
      action: 'batch',
      window: 'web',
      capture: true,
      steps: [
        { action: 'fill', element: field.element, value: 'Test 蓝鹦鹉' },
        { action: 'click', x: option.x, y: option.y },
        { action: 'press', element: button.element },
      ],
    })
  }
  if (i === 14) {
    const picture = body.messages.at(-1).content.at(-1).image_url.url
    assert(picture.startsWith('data:image/jpeg;base64,/9j/'))
    const result = JSON.parse(body.messages.at(-2).content)
    assert.equal(result.completed, 3)
    assert(!result.jpeg)
    assert.match(result.text, /Confirmed once/)
    return answer(res, 'Form confirmed once.')
  }
  if (i === 15) return check('complete', 'The three actions were verified.')
  assert(!body.tools)
  assert.equal(body.messages.length, 1)
  answer(res, 'Intentional miss for a local diagnostic.')
}
async function pick(page, frame, option, value) {
  await frame.locator('#' + option + ':enabled').click()
  if (option === 'access')
    page.once('dialog', async (d) => {
      await d.accept()
    })
  await frame.locator('#items [data-id="' + value + '"]').click()
  await frame.locator('#' + option + '[data-mode="' + value + '"]').waitFor()
}
async function ui({ start, user, api, key, calls, discovery }) {
  let app = await start()
  let selected
  try {
    const page = await app.page(settings)
    await page.locator('#cc-list').getByText('Test connection', { exact: true }).waitFor()
    assert.equal(discovery(), 0)
    assert.equal(await page.locator('#cc-list input:checked').count(), 0)
    assert(
      !JSON.stringify(await page.evaluate(() => window.keaDesktop.invoke('state'))).includes(key),
    )
    console.log('Found the CC Switch fixture without sending any requests.')
    await page.locator('.brand img').evaluate(async (icon) => {
      await icon.decode()
      if (!icon.naturalWidth || icon.naturalWidth !== icon.naturalHeight)
        throw new Error('The desktop icon is missing or distorted.')
    })
    await capture(page, 'desktop-start')
    await page.locator('[data-tab="computer"]').click()
    if (process.platform === 'darwin') {
      await page.locator('#cu-mac:visible').waitFor()
      assert.match(await page.locator('#screen-status').innerText(), /Allowed|Permission needed/)
    } else await page.getByText(/current Windows desktop/).waitFor()
    await page.locator('#computer-test').click()
    const verdict = page.locator('#computer-result[data-pass]')
    await verdict.waitFor({ timeout: 25000 })
    assert.equal(await verdict.getAttribute('data-pass'), 'true', await verdict.innerText())
    await capture(page, 'desktop-computer')
    const size = await page.evaluate(() => ({ width: innerWidth, height: innerHeight }))
    await page.setViewportSize({ width: 560, height: 480 })
    await page.emulateMedia({ colorScheme: 'dark' })
    assert(
      await page.evaluate(() => {
        const pane = document.querySelector('main')
        return document.body.scrollWidth <= innerWidth && pane.scrollWidth <= pane.clientWidth
      }),
    )
    await capture(page, 'desktop-computer-narrow')
    await page.setViewportSize(size)
    await page.emulateMedia({ colorScheme: null })
    assert.equal(calls(), 0)
    assert.equal(discovery(), 0)
    console.log('Computer use settings, permission readout and local input + screenshot check OK.')
    await page.locator('[data-tab="connections"]').click()
    await page.locator('#add-api').click()
    await page.locator('#api-label').fill('My model')
    await page.locator('#api-base').fill(api)
    await page.locator('#api-protocol').selectOption('chat')
    await page.locator('#api-key').fill(key)
    await page.locator('#api-connect').click()
    await page.locator('#api[open]').waitFor({ state: 'detached' })
    await page.locator('#start-chat:enabled').waitFor()
    assert.equal(await page.locator('#current-model').textContent(), 'local-demo')
    assert.equal(discovery(), 1)
    assert(!(await page.locator('#api-key').inputValue()), 'API key input was not cleared.')
    await page.locator('#channel-list button[title^="Settings for"]').first().click()
    const choice = page.locator('#model')
    const facts = page.locator('#model-facts')
    const fields = page.locator('#manual-limits')
    assert.match(await facts.innerText(), /Price unknown/)
    assert(await fields.isHidden())
    await choice.selectOption('second-model')
    assert(await fields.isVisible())
    await page.locator('#max-output').fill('2048')
    await page.locator('#context-window').fill('16000')
    await choice.selectOption('gpt-6.3-astra')
    assert(await fields.isHidden())
    assert.match(await facts.innerText(), /1,050,000/)
    assert.match(await facts.innerText(), /128,000/)
    assert.match(await facts.innerText(), /Estimated API cost/i)
    await capture(page, 'model-reference')
    await choice.selectOption('partial-model')
    assert(await page.locator('#context-window').isHidden())
    assert(await page.locator('#max-output').isVisible())
    await choice.selectOption('second-model')
    assert.equal(await page.locator('#max-output').inputValue(), '2048')
    assert.equal(await page.locator('#context-window').inputValue(), '16000')
    await page.locator('#configure [data-close]').first().click()
    assert.equal(discovery(), 1)
    console.log('Known, partially known and private model fields, estimates and drafts OK.')
    await page.locator('#start-chat').click()
    const view = await app.page(chat)
    const frame = view.frameLocator('iframe')
    await frame.locator('#access:enabled').waitFor()
    assert(!(await readFile(join(user, 'channels.v1'))).includes(key))
    assert.equal(await frame.locator('body').evaluate(() => typeof window.keaDesktop), 'undefined')
    await capture(view, 'desktop-chat')
    await frame.locator('#input').fill('Continue on a broken connection')
    await frame.locator('#input').press('Enter')
    await frame.getByText('Welcome back.', { exact: true }).waitFor()
    assert.equal(calls(), 2)
    await frame.locator('.interrupted-stream').waitFor()
    await pick(view, frame, 'access', 'approve')
    await pick(view, frame, 'work', 'persistent')
    await frame.locator('#input').fill('Check Bash, Git and desktop status.')
    await frame.locator('#input').press('Enter')
    try {
      await frame
        .locator('#conversation')
        .getByText('Goal checked', { exact: true })
        .waitFor({ timeout: 60000 })
    } catch (error) {
      console.log(
        'Interrupted after fixture request',
        calls(),
        await frame
          .locator('body')
          .evaluate((b) => ({
            statuses: [...b.querySelectorAll('[role=status], .error')].map((e) => e.className),
            access: b.querySelector('#access')?.dataset.mode,
            work: b.querySelector('#work')?.dataset.mode,
            messageCount: b.querySelectorAll('article').length,
          }))
          .catch(() => 'detached'),
      )
      throw error
    }
    assert.equal(calls(), 9)
    await capture(view, 'desktop-persistent')
    console.log(
      'Local Bash, Git, desktop status, local and model approvals and Persistent checks OK.',
    )
    await frame.locator('#input:enabled').fill('Fill and verify the local sample form once.')
    await frame.locator('#input').press('Enter')
    await frame.getByText('Form confirmed once.', { exact: true }).waitFor({ timeout: 30000 })
    await frame.locator('#conversation').getByText('Goal checked', { exact: true }).nth(1).waitFor()
    assert.equal(calls(), 15)
    const sequence = frame.locator('summary').filter({ hasText: 'fill → click → press' })
    await sequence.waitFor()
    assert.match(await sequence.innerText(), /3 steps · [\d,]+ ms/)
    await capture(view, 'computer-chat')
    console.log(
      'Background browser, scoped labels, reviewed batch, screenshot and submission verified.',
    )
    await frame.locator('#input').fill('A draft to recover')
    await view.waitForFunction(
      async () =>
        (await window.keaDesktop.readWorkspace()).values['composer:default']?.text ===
        'A draft to recover',
    )
    const reconnected = view.waitForEvent('framenavigated', {
      predicate: (f) => f === view.mainFrame() && /^http:/.test(f.url()),
    })
    await Promise.all([reconnected, Promise.resolve().then(() => app.crashService())])
    await frame.getByText('Welcome back.', { exact: true }).waitFor()
    await frame.locator('#access[data-mode="sandbox"]').waitFor()
    assert.equal(await frame.locator('#input').inputValue(), 'A draft to recover')
    assert.equal(calls(), 15)
    console.log(
      'Recovered from an unexpected service exit without restoring privileges or running tools.',
    )
    await frame.locator('#settings').click()
    const next = await app.page(settings)
    await next.locator('#cc-list input').check()
    await next.locator('#import').click()
    await next.locator('#cc-list').getByText('Imported', { exact: true }).waitFor()
    assert.equal(discovery(), 2)
    await next.locator('[data-tab="checks"]').click()
    await next.locator('#fingerprint:enabled').waitFor()
    await next.locator('#seed').fill('installed-probe')
    await next.locator('#reasoning').click()
    await next.locator('#reports .review').waitFor({ timeout: 45000 })
    assert.equal(calls(), 21)
    await next.locator('#fingerprint').click()
    await next.locator('#reports .inconclusive').waitFor({ timeout: 45000 })
    assert.equal(calls(), 24)
    await frame.locator('#model[title*="paused"]').waitFor()
    await capture(next, 'desktop-checks')
    console.log(
      'CC import, six reasoning requests, three fingerprint requests and learning protection OK.',
    )
    await next.locator('[data-tab="learning"]').click()
    await capture(next, 'desktop-learning')
    await next.close()
    await frame.locator('#new').click()
    await frame.locator('.chat:not([data-id="default"]).selected').waitFor()
    const other = view.frameLocator('iframe')
    await other.locator('#input:enabled').fill('Another unsent draft')
    selected = new URL(view.url()).hash.slice(1)
    assert.match(selected, /^chat-[a-f0-9]{32}$/)
    await view.waitForFunction(
      async (id) =>
        (await window.keaDesktop.readWorkspace()).values['composer:' + id]?.text ===
        'Another unsent draft',
      selected,
    )
    console.log('Custom API, /models, private store, chat, interrupted streaming, Settings OK.')
  } finally {
    await app.close()
  }
  app = await start()
  try {
    const view = await app.page(chat)
    const frame = view.frameLocator('iframe')
    await frame.locator('#input:enabled').waitFor()
    assert.equal(new URL(view.url()).hash.slice(1), selected)
    assert.equal(await frame.locator('#input').inputValue(), 'Another unsent draft')
    await frame.locator('.chat[data-id="default"] .chat-link').click()
    await frame.getByText('Welcome back.', { exact: true }).waitFor()
    assert.equal(await frame.locator('#input').inputValue(), 'A draft to recover')
    assert.equal(calls(), 24)
    await view.frameLocator('iframe').locator('#access[data-mode="sandbox"]').waitFor()
    console.log('Relaunch preserved the conversation without replay.')
  } finally {
    await app.close()
  }
}
export const acceptance = { reply, ui }
