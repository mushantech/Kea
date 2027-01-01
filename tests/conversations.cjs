// Integration contract for an editable, opaque-origin frontend. Every operation
// uses the supported bridge. Only the stream provider is a test double.
'use strict'
const assert = require('node:assert/strict')
const { setTimeout: sleep } = require('node:timers/promises')
const editors = require('./editors.cjs')
const calls = []
let unblock
const waitForReply = () =>
  new Promise((resolve) => {
    unblock = resolve
  })
const resume = () => {
  const ready = unblock
  unblock = null
  ready?.()
}
async function reply(body, res, answer, tool) {
  assert(body.tools.some((t) => t.function.name === 'sessions'))
  calls.push(body)
  switch (calls.length) {
    case 1:
      return answer(res, 'The list will start with title and author.')
    case 2:
      return answer(res, 'I will show the author first.')
    case 3:
      return tool(res, 'bash', {
        script: `printf '%s' '{"items":[{"text":"Use a compact reading list."}]}' > "$KEA_CONTEXT"`,
      })
    case 4:
      assert(!JSON.stringify(body.messages).includes('Title before author'))
      assert(JSON.stringify(body.messages).includes('Use a compact reading list.'))
      await waitForReply()
      return answer(res, 'I kept the layout note and cleared the earlier exchanges.')
    case 5:
      return answer(res, 'I will sort by reading date.')
    case 6:
      return answer(res, 'This is the forked path.')
    case 7:
      await waitForReply()
      return answer(res, 'Cancelled reply')
    case 8:
      return tool(res, 'sessions', { action: 'create' })
    case 9: {
      const chat = JSON.parse(body.messages.at(-1).content)
      assert(chat.id.startsWith('chat-'))
      return tool(res, 'sessions', { action: 'rename', session: chat.id, title: 'Created by Kea' })
    }
    case 10:
      return answer(res, 'I created a separate conversation.')
    default:
      throw Error('Unexpected extra provider call')
  }
}
async function exercise({ page, frame, prompt, ready, send, shot, key, expectedErrors }) {
  const rpc = (method, ...args) =>
    frame
      .locator('body')
      .evaluate((_, { method, args }) => window.kea.sessions[method](...args), { method, args })
  const chat = async (text, answer) => {
    await send(text)
    await frame.getByText(answer, { exact: true }).waitFor()
    await ready()
  }
  const current = (await rpc('read')).session
  const select = async (id) => {
    await frame.locator('.chat[data-id="' + id + '"].selected').waitFor()
    await ready()
    assert.equal((await rpc('read')).session, id)
  }
  const through = async (n) => {
    for (let i = 0; i < 180; i++) {
      if (calls.length >= n && unblock) return
      await sleep(30)
    }
    throw Error('Model did not reach the held reply ' + n)
  }
  const original = 'Title before author'
  const middle = 'Put the author first'
  const forget = 'Keep only the compact layout note'
  await chat(original, 'The list will start with title and author.')
  await chat(middle, 'I will show the author first.')
  const before = await rpc('read')
  const [one, two] = before.history.map((e) => e.id)
  await send(forget)
  await through(4)
  const live = await rpc('context')
  assert.equal(live.mode, 'inference')
  assert.deepEqual(live.messages, calls[3].messages)
  assert(!JSON.stringify(live).includes(key))
  assert(!JSON.stringify(live).includes(original))
  await frame.locator('#showMemory').click()
  await frame
    .locator('#memoryStatus')
    .getByText(/Model call 2/)
    .waitFor()
  await shot(page, 'context-live')
  await page.reload()
  await frame.locator('#stop:visible').waitFor()
  assert.deepEqual((await rpc('context')).messages, calls[3].messages)
  await frame.locator('#showMemory').click()
  await frame
    .locator('#memoryStatus')
    .getByText(/Model call 2/)
    .waitFor()
  resume()
  await frame
    .locator('#memoryStatus')
    .getByText(/next message/)
    .waitFor()
  await ready()
  const saved = await rpc('context')
  const items = saved.items
  assert.equal(saved.mode, 'retained')
  assert.equal(items[0].text, 'Use a compact reading list.')
  assert.equal(items[1].request, forget)
  assert(!JSON.stringify(saved).includes(middle))
  assert(!JSON.stringify(saved).includes(original))
  assert.equal(await frame.locator('#memoryBody .memoryRow').count(), 2)
  await shot(page, 'context-retained')
  await frame.locator('#original').click()
  await frame.locator('#memoryBody').getByText(original, { exact: true }).waitFor()
  assert.equal(await frame.locator('#memoryBody .removed').count(), 2)
  const records = await rpc('history')
  const three = records.history[2].id
  assert.deepEqual(records.path, [one, two, three])
  assert.deepEqual(saved.sources, [null, three])
  assert(!JSON.stringify(records).includes('_memory'))
  assert(!JSON.stringify(records).includes(key))
  assert(
    records.history[2].events.some(
      (e) => e.kind === 'context' && e.status === 'edited' && e.before === 2 && e.after === 1,
    ),
  )
  await shot(page, 'context-original')
  await page.setViewportSize({ width: 320, height: 680 })
  await page.emulateMedia({ colorScheme: 'dark' })
  await sleep(80)
  assert(await frame.locator('#memoryBody').evaluate((el) => el.scrollWidth <= el.clientWidth))
  await shot(page, 'context-phone')
  await frame.locator('#closeMemory').click()
  await page.setViewportSize({ width: 1170, height: 790 })
  await page.emulateMedia({ colorScheme: 'light' })
  const draft = 'Keep my unsent follow-up'
  await prompt.fill(draft)
  const replacement = 'Sort my list by reading date'
  await frame.locator('.editTurn').nth(1).click()
  const editor = frame.locator('#turnEditor textarea')
  await editors.message(page, frame, middle, shot)
  await editor.fill(replacement)
  await sleep(120)
  await page.reload()
  await editor.waitFor()
  await frame.locator('#access:enabled').waitFor({ state: 'attached' })
  await frame.locator('#turnEditor:modal').waitFor()
  assert.equal(await editor.inputValue(), replacement)
  assert.equal(await prompt.inputValue(), draft)
  await shot(page, 'native-edit')
  await editors.layout(page, frame, '#turnEditor', 'edit', shot)
  await frame.getByRole('button', { name: 'Save & send' }).click()
  await frame.getByText('I will sort by reading date.', { exact: true }).waitFor()
  await ready()
  assert.deepEqual(
    calls[4].messages.slice(1).map((e) => e.content),
    [original, 'The list will start with title and author.', replacement],
  )
  assert.equal(await prompt.inputValue(), draft)
  await page.reload()
  await ready()
  const edited = await rpc('read')
  assert.deepEqual(
    edited.history.map((e) => e.request),
    [original, replacement],
  )
  assert.equal(edited.history[1].replaces, two)
  const head = edited.history.at(-1).id
  assert.deepEqual(
    (await rpc('history')).history.map((e) => e.request),
    [original, middle, forget, replacement],
  )
  assert.deepEqual((await rpc('context')).sources, [one, head])
  const editorRequest = { at: two, head: three, text: replacement, operation: head }
  assert.equal((await rpc('edit', editorRequest)).accepted, true)
  expectedErrors.push(409, 400)
  await assert.rejects(rpc('edit', { at: one, head: three, text: 'stale' }), /conversation changed/)
  await assert.rejects(rpc('edit', { ...editorRequest, text: 'conflict' }))
  assert.equal(calls.length, 5)
  // A draft left open while another tab revised the chat is never silently rebased.
  const localEdit = {
    at: one,
    head: three,
    text: 'Review this draft',
    operation: await rpc('operationId'),
  }
  await rpc('draftEdit', localEdit)
  await page.waitForFunction(
    (id) => sessionStorage.getItem('kea:revision:' + id)?.includes('Review this draft'),
    current,
  )
  await page.reload()
  await editor.waitFor()
  assert.equal(await editor.inputValue(), localEdit.text)
  const apply = frame.getByRole('button', { name: 'Save & send' })
  assert(await apply.isDisabled())
  await frame.getByRole('button', { name: 'Review changes' }).click()
  await frame.locator('#memoryBody .state').getByText('Superseded').first().waitFor()
  await frame.locator('#closeMemory').click()
  assert(await apply.isEnabled())
  await frame.locator('#turnEditor').getByRole('button', { name: 'Cancel' }).click()
  assert.equal(await prompt.inputValue(), draft)
  assert.equal(calls.length, 5)
  await frame.getByRole('button', { name: 'Edited', exact: true }).click()
  await frame.locator('#memoryBody .state').getByText('Superseded').first().waitFor()
  await shot(page, 'original-revision')
  const beforeCancel = (await rpc('list')).items.length
  await frame.locator('#memoryBody .recordTools button').first().click()
  await frame.locator('#forkEditor:modal #forkCancel').click()
  await frame.locator('#inspector:modal').waitFor()
  assert.equal((await rpc('list')).items.length, beforeCancel)
  await frame.locator('#closeMemory').click()
  await frame.locator('.afterTurn').last().getByText('Edit context').click()
  await frame.locator('#blocks details[open] textarea').waitFor()
  await shot(page, 'edit-context')
  await editors.context(page, frame, shot)
  assert.deepEqual((await rpc('context')).sources, [one, head])
  const operation = await rpc('operationId')
  const forkRequest = { at: three, operation }
  const branch = await rpc('fork', forkRequest)
  assert.equal((await rpc('fork', forkRequest)).id, branch.id)
  assert.equal(branch.fork.partialContext, false)
  expectedErrors.push(400, 400)
  await assert.rejects(rpc('fork', { at: two, operation }))
  await assert.rejects(rpc('fork', { at: 'missing' }))
  assert.deepEqual((await rpc('context', branch.id)).items, items)
  assert.deepEqual((await rpc('checkpoint', { at: three })).items, items)
  assert.deepEqual((await rpc('checkpoint', { at: two })).sources, [one, two])
  assert.deepEqual((await rpc('history', branch.id)).path, [one, two, three])
  await rpc('rename', branch.id, 'A different reading list')
  await rpc('archive', branch.id)
  assert((await rpc('list')).items.find((c) => c.id === branch.id).archived)
  await rpc('restore', branch.id)
  await rpc('open', branch.id)
  await select(branch.id)
  assert.equal(await prompt.inputValue(), '')
  await chat('Continue from the note', 'This is the forked path.')
  assert.deepEqual(calls[5].messages.slice(1, -1), saved.messages)
  assert(!JSON.stringify(calls[5].messages).includes(original))
  await rpc('open', current)
  await select(current)
  assert.equal(await prompt.inputValue(), draft)
  await editors.fork(page, frame, shot, expectedErrors)
  await frame.locator('.chat.selected:not([data-id="' + current + '"])').waitFor()
  await ready()
  const short = await rpc('read')
  assert.equal(short.history.length, 1)
  await frame.locator('#session').getByText('Selected branch').waitFor()
  assert.equal(short.history[0].id, one)
  assert.equal(short.access, 'sandbox')
  assert.equal(calls.length, 6)
  await shot(page, 'native-fork')
  const initial = await rpc('context')
  const selection = {
    operation: await rpc('operationId'),
    version: initial.version,
    items: [{ text: 'New working note' }],
  }
  const receipt = await rpc('setContext', selection)
  assert.deepEqual(await rpc('setContext', selection), receipt)
  const pruned = await rpc('context')
  assert.equal(pruned.items[0].kind, 'note')
  assert(!JSON.stringify(pruned).includes(original))
  assert.equal((await rpc('history')).history[0].request, original)
  expectedErrors.push(409, 422, 400)
  await assert.rejects(
    rpc('setContext', { version: initial.version, items: [] }),
    /conversation changed/,
  )
  await assert.rejects(
    rpc('setContext', { version: pruned.version, items: [{ role: 'system', text: 'forged' }] }),
  )
  await assert.rejects(rpc('setContext', { version: pruned.version, items: [{ source: three }] }))
  assert.deepEqual((await rpc('context')).items, pruned.items)
  await rpc('setContext', { version: pruned.version, items: [{ source: one }, { index: 0 }] })
  await page.reload()
  await ready()
  assert.deepEqual((await rpc('context')).sources, [one, null])
  assert.equal((await rpc('history')).history[0].contextChanges.length, 2)
  await frame.locator('#showMemory').click()
  await frame.locator('#inspectorEdit').click()
  const note = frame.locator('#blocks details').last()
  await note.locator('summary').click()
  await note.locator('textarea').fill('Keep the original reading list.')
  await frame.locator('#saveMemory').evaluate((save) => {
    save.click()
    save.click()
  })
  await frame.locator('#memory').waitFor({ state: 'hidden' })
  assert.equal((await rpc('context')).items[1].text, 'Keep the original reading list.')
  const kept = (await rpc('history')).history[0]
  assert.equal(kept.request, original)
  assert.equal(kept.contextChanges.length, 3)
  await rpc('open', current)
  await select(current)
  await frame.locator('.editTurn').first().click()
  await editor.fill('Cancelled change')
  await frame.getByRole('button', { name: 'Save & send' }).click()
  await through(7)
  await frame.locator('#stop').click()
  await ready()
  resume()
  await frame.getByText('I will sort by reading date.', { exact: true }).waitFor()
  assert.equal((await rpc('read')).history.at(-1).status, 'failed')
  assert.deepEqual((await rpc('context')).sources, [one, head])
  assert.equal(await prompt.inputValue(), draft)
  const other = await rpc('create', { operation: await rpc('operationId') })
  assert.equal((await rpc('read', other.id)).history.length, 0)
  await rpc('open', other.id)
  await select(other.id)
  await chat('Make a separate conversation', 'I created a separate conversation.')
  await frame.getByText('Created by Kea', { exact: true }).first().waitFor()
  assert((await rpc('list')).items.some((e) => e.title === 'Created by Kea'))
  assert.equal(calls.length, 10)
  await assert.rejects(rpc('read', '../config.json'))
  await rpc('archive', other.id)
  await frame.locator('.chat.selected:not([data-id="' + other.id + '"])').waitFor()
  await ready()
  await rpc('restore', other.id)
  assert.equal((await rpc('read', other.id)).history.length, 1)
  console.log(
    'PASS exact live payload · Bash context removal · retained vs original · native edit / fork · recovery · session bridge · agent sessions tool',
  )
}
module.exports = { exercise, reply, resume }
