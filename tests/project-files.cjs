// Project files and the complete editable workspace run in the actual
// sandboxed frame. No native file chooser or live provider is needed here.
'use strict'
const assert = require('node:assert/strict')
const fs = require('node:fs/promises')
const { join } = require('node:path')
const csv = 'week,items\r\nMon,13\r\nTue,27\r\nWed,34\r\n'
const svg =
  '<svg xmlns="http://www.w3.org/2000/svg" width="520" height="164" viewBox="0 0 520 164">' +
  '<rect width="520" height="164" fill="#f6fafb"/><g fill="#1886a5">' +
  '<rect x="42" y="88" width="114" height="48" rx="5"/><rect x="203" y="40" width="114" height="96" rx="5"/>' +
  '<rect x="364" y="18" width="114" height="118" rx="5"/></g>' +
  '<g font-family="system-ui" font-size="12" fill="#526269" text-anchor="middle">' +
  '<text x="99" y="154">Mon</text><text x="260" y="154">Tue</text><text x="421" y="154">Wed</text></g></svg>'
const folder = 'Weekly reports'
const table = folder + '/totals.csv'
const chart = folder + '/chart.svg'
const answer =
  'Project verified\n\n![Daily totals](./Weekly%20reports/chart.svg)\n\n[Download CSV](Weekly%20reports/totals.csv)'
async function prepare(root) {
  await fs.mkdir(join(root, folder))
  await fs.writeFile(join(root, table), csv)
  await fs.writeFile(join(root, chart), svg)
  await fs.writeFile(join(root, 'markup.html'), '<script>window.status="executed"</script>')
  await fs.symlink(join(root, '..', 'proof'), join(root, 'linked.csv'))
}

async function alignment(frame) {
  assert(await frame.locator('#meter-count').isVisible())
  assert(await frame.locator('#meter-arc').isVisible())
  const boxes = await frame.locator('body').evaluate(() => {
    const ids = [
      'refreshUI',
      'theme-switch',
      'showMemory',
      'composer',
      'folder',
      'meter',
      'model',
      'effort',
      'access',
    ]
    const rects = {}
    for (const id of ids) {
      if (document.querySelectorAll('#' + id).length !== 1)
        throw Error('Unreachable or duplicate ' + id)
      const node = document.getElementById(id)
      const r = node.getBoundingClientRect()
      if (r.width <= 0 || r.right > innerWidth + 0.5 || r.left < 0 || r.bottom > innerHeight + 0.5)
        throw Error('Outside viewport: ' + id + ' at ' + innerWidth)
      rects[id] = { left: r.left, right: r.right, center: r.y + r.height / 2 }
    }
    return rects
  })
  for (const row of [
    ['theme-switch', 'showMemory', 'refreshUI'],
    ['folder', 'meter', 'model', 'effort', 'access'],
  ]) {
    for (let i = 1; i < row.length; i++) {
      const prev = boxes[row[i - 1]],
        next = boxes[row[i]]
      assert(Math.abs(prev.center - next.center) < 0.6, 'Vertical alignment for ' + row[i])
      assert(next.left - prev.right >= 3, 'Missing gap before ' + row[i])
    }
  }
  assert(
    Math.abs(boxes.folder.left - boxes.composer.left) < 0.6,
    'Project folder starts at composer edge',
  )
}
async function checkDownload(page, button, filename, bytes) {
  const [download] = await Promise.all([page.waitForEvent('download'), button.click()])
  assert.equal(download.suggestedFilename(), filename)
  assert.deepEqual(await fs.readFile(await download.path()), Buffer.from(bytes))
  await download.delete()
}
async function popup(page, locator) {
  const [view] = await Promise.all([page.waitForEvent('popup'), locator.click()])
  view.setDefaultTimeout(6500)
  await view.locator('header strong').waitFor()
  assert(await view.evaluate(() => !window.opener))
  return view
}
async function exercise({ page, frame, ready, shot, project, expectedErrors }) {
  const image = frame.locator('.file-zoom img')
  const target = frame.locator('.project-file[data-path="' + table + '"]')
  await image.waitFor()
  assert.equal(await image.evaluate((n) => n.naturalWidth), 520)
  assert.equal(await target.count(), 1)
  await alignment(frame)
  await page.mouse.move(200, 90)
  await shot(page, 'files')
  const picture = await popup(page, frame.locator('.file-zoom'))
  await picture.locator('main img').waitFor()
  assert.equal(
    await picture.locator('main img').evaluate((n) => n.decode().then(() => n.naturalWidth)),
    520,
  )
  await checkDownload(picture, picture.locator('header button'), 'chart.svg', svg)
  await picture.close()
  const data = await popup(page, target.locator('.file-open'))
  assert.equal(await data.locator('main pre').textContent(), csv)
  await data.close()
  await checkDownload(page, target.locator('.file-download'), 'totals.csv', csv)
  const revealed = []
  await page.route('**/api/reveal/*', async (route) => {
    revealed.push([route.request().method(), route.request().postDataJSON()])
    await route.fulfill({ json: { requested: true } })
  })
  await Promise.all([
    page.waitForResponse((response) => response.url().includes('/api/reveal/')),
    target.locator('.file-locate').click(),
  ])
  assert.deepEqual(revealed, [['POST', { path: table }]])
  await page.unroute('**/api/reveal/*')
  const body = frame.locator('body')
  assert(
    await body.evaluate(async () => {
      const file = await kea.files.read('Weekly reports/totals.csv')
      return file instanceof File && file.type.startsWith('text/csv') && file.name === 'totals.csv'
    }),
  )
  await body.evaluate(() => {
    kea.ui.addHeaderButton({
      id: 'extraAction',
      label: 'Test action',
      onClick: () => {
        document.body.dataset.clicked = 'yes'
      },
    })
  })
  await frame.locator('#topbar #headerActions #extraAction').click()
  assert.equal(await body.getAttribute('data-clicked'), 'yes')
  await frame.locator('#theme-switch').click()
  await frame.locator('html[data-theme=dark]').waitFor()
  await frame.locator('#input').fill('Keep my draft')
  await page.waitForFunction(() => {
    const key = 'kea:composer:' + location.hash.slice(1)
    return JSON.parse(sessionStorage.getItem(key))?.text === 'Keep my draft'
  })
  await page.reload()
  await ready()
  await frame.locator('html[data-theme=dark]').waitFor()
  assert.equal(await frame.locator('#input').inputValue(), 'Keep my draft')
  await image.waitFor()
  await shot(page, 'files-dark')
  for (const width of [320, 375, 390, 425, 540, 600, 768, 821, 1040, 1140]) {
    await page.setViewportSize({ width, height: 740 })
    await alignment(frame)
    assert(
      await body.evaluate(
        () =>
          document.getElementById('scroller').scrollWidth <=
          document.getElementById('scroller').clientWidth,
      ),
    )
    if (width === 390) await shot(page, 'files-phone')
  }
  await frame.locator('#theme-switch').click()
  await frame.locator('html[data-theme=light]').waitFor()
  await frame.locator('#input').fill('')
  await body.evaluate(() => kea.ui.preference('theme', 'system'))
  const result = await body.evaluate(async () => {
    const blocked = []
    for (const name of [
      '../proof',
      '/etc/hosts',
      '.git/config',
      'dir/../file.csv',
      '//example.invalid/a',
      'file:///tmp/file',
      'https://example.invalid/foo.png',
    ]) {
      try {
        await kea.files.read(name)
      } catch {
        blocked.push(name)
      }
    }
    return blocked.length
  })
  assert.equal(result, 7)
  expectedErrors.push(404)
  assert(
    await body.evaluate(() =>
      kea.files.read('linked.csv').then(
        () => false,
        () => true,
      ),
    ),
  )
  const render = async (text) =>
    body.evaluate((doc, source) => {
      let node = document.getElementById('probe')
      if (!node) {
        node = document.createElement('div')
        node.id = 'probe'
        document.getElementById('conversation').append(node)
      }
      markdown(node, source)
    }, text)
  const sample = String.fromCharCode(96)
  const message =
    sample +
    'Weekly reports/totals.csv' +
    sample +
    '\n\n[Source](markup.html)\n\n![Later](later.svg)\n\n' +
    sample.repeat(3) +
    '\n[Not a link](folder-test.txt)\n' +
    sample.repeat(3)
  expectedErrors.push(404)
  await render(message)
  const probe = frame.locator('#probe')
  await probe.locator('.file-status button').waitFor()
  assert.equal(await probe.locator('.project-file').count(), 3)
  await fs.writeFile(join(project, 'later.svg'), svg)
  await probe.locator('.file-status button').click()
  await probe.locator('.file-zoom img').waitFor()
  await probe.locator('img').evaluate((n) => (n.dataset.stable = 'yes'))
  await render(message + '\n\nMore text')
  assert.equal(await probe.locator('img').getAttribute('data-stable'), 'yes')
  const html = await popup(page, probe.locator('[data-path="markup.html"] .file-open'))
  assert.match(await html.locator('pre').textContent(), /^<script>/)
  assert.equal(await html.locator('script').count(), 0)
  await html.close()
  await probe.evaluate((el) => el.remove())
  console.log(
    'PASS project images · open and download · byte integrity · retries · isolation · theme and toolbar alignment',
  )
}
module.exports = { answer, prepare, exercise, alignment }
