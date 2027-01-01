// Verify the real dialogs in the personal workspace, including short screens.
'use strict'
const assert = require('node:assert/strict')

async function layout(page, frame, selector, name, shot) {
  const dialog = frame.locator(selector + ':modal')
  const desktop = page.viewportSize()
  async function check() {
    const issues = await dialog.evaluate((d) => {
      const bad = []
      for (const el of [d, ...d.querySelectorAll('.sheet-body, .sheet-footer, .sheet-head')]) {
        if (el.scrollWidth > el.clientWidth + 1) bad.push(el.className + ' overflows')
      }
      const footer = d.querySelector('.sheet-footer')
      for (const button of footer.querySelectorAll('button:not([hidden])')) {
        const r = button.getBoundingClientRect()
        if (r.left < 0 || r.right > innerWidth || r.top < 0 || r.bottom > innerHeight || !r.height)
          bad.push(button.id + ' out of bounds')
      }
      return bad
    })
    assert.deepEqual(issues, [], selector + ' at ' + page.viewportSize().width)
  }
  await check()
  await page.emulateMedia({ colorScheme: 'dark' })
  await frame.locator('html[data-theme=dark]').waitFor()
  await page.setViewportSize({ width: 320, height: 640 })
  await check()
  if (selector === '#memory') {
    await frame.locator('#blocks textarea:focus').evaluate(async (field) => {
      await new Promise((resolve) => requestAnimationFrame(() => requestAnimationFrame(resolve)))
      const { top, bottom } = field.getBoundingClientRect()
      const area = field.closest('#blocks').getBoundingClientRect()
      if (top < area.top || bottom > area.bottom) throw Error('Focused note outside the editor')
    })
  }
  await shot(page, name + '-phone')
  await page.setViewportSize({ width: 680, height: 320 })
  await check()
  await page.setViewportSize(desktop)
  await page.emulateMedia({ colorScheme: 'light' })
  await frame.locator('html[data-theme=light]').waitFor()
}

async function message(page, frame, original, shot) {
  const field = frame.locator('#turnText')
  const reset = frame.locator('#turnReset')
  const send = frame.locator('#turnApply')
  assert.equal(await field.inputValue(), original)
  assert(await send.isDisabled())
  assert(await reset.isDisabled())
  const multiline = '按阅读日期排序，最近读过的放在前面。📚\n'.repeat(24)
  await field.fill(multiline)
  await field.press('Shift+Enter')
  assert.equal(await field.inputValue(), multiline + '\n')
  await layout(page, frame, '#turnEditor', 'edit-long', shot)
  await reset.click()
  assert.equal(await field.inputValue(), original)
  assert(await send.isDisabled())
  assert(await reset.isDisabled())
  assert(await field.evaluate((el) => document.activeElement === el))
}

async function context(page, frame, shot) {
  const row = frame.locator('#blocks details[open]')
  const field = row.locator('textarea')
  const remove = row.locator('.remove-item')
  const save = frame.locator('#saveMemory')
  assert(await save.isDisabled())
  const before = await field.inputValue()
  await remove.click()
  assert(await field.isDisabled())
  assert.equal(await row.locator('.context-change').textContent(), 'Removed')
  assert(await save.isEnabled())
  await remove.click()
  assert.equal(await field.inputValue(), before)
  assert(await save.isDisabled())
  await field.fill('Sort by reading date, newest first.')
  assert.equal(await row.locator('.context-change').textContent(), 'Edited')
  await frame.locator('#newNote').click()
  const note = frame.locator('#blocks textarea').last()
  await save.click()
  await frame
    .locator('#editMemoryStatus')
    .getByText(/Enter text/)
    .waitFor()
  await note.fill('Keep the reply concise.')
  await shot(page, 'edit-notes')
  await layout(page, frame, '#memory', 'context-editor', shot)
  await frame.locator('#discard').click()
}

// Simulate failure after the child was created. Retrying its name should
// preserve the field and use the same child, even on double submission.
async function fork(page, frame, shot, expectedErrors) {
  const api = '**/api/sessions'
  let forks = 0
  let names = 0
  const intercept = async (route) => {
    const request = route.request()
    if (request.method() === 'POST') {
      const { kind } = request.postDataJSON()
      if (kind === 'fork') forks++
      if (kind === 'rename' && ++names === 1) {
        expectedErrors.push(409)
        return route.fulfill({ status: 409, json: { error: 'Choose another name and try again.' } })
      }
    }
    return route.continue()
  }
  await page.route(api, intercept)
  await frame.locator('.forkTurn').first().click()
  await frame.locator('#forkEditor:modal').waitFor()
  await frame
    .locator('#forkPoint')
    .getByText('The list will start with title and author.')
    .waitFor()
  await shot(page, 'fork-editor')
  const name = frame.locator('#forkName')
  await name.fill('Reading list · short version')
  await layout(page, frame, '#forkEditor', 'fork', shot)
  await frame.locator('#forkForm').evaluate((form) => {
    form.requestSubmit()
    form.requestSubmit()
  })
  await frame
    .locator('#forkStatus')
    .getByText(/Fork created.*Choose another name/)
    .waitFor()
  assert.equal(await name.inputValue(), 'Reading list · short version')
  await name.fill('Selected branch')
  await name.press('Enter')
  await frame.locator('#session').getByText('Selected branch').waitFor()
  await page.unroute(api, intercept)
  assert.equal(forks, 1)
  assert.equal(names, 2)
}
module.exports = { layout, message, context, fork }
