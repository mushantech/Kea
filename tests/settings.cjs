// Settings normally runs in Electron. This isolated page lets us control the
// order of local reference lookups and exercise narrower browser layouts.
'use strict'
const assert = require('node:assert/strict')
const { join } = require('node:path')
const { pathToFileURL } = require('node:url')

module.exports = async function settings(browser) {
  const page = await browser.newPage({ viewport: { width: 360, height: 720 }, colorScheme: 'dark' })
  page.setDefaultTimeout(4500)
  const errors = []
  page.on('pageerror', (e) => errors.push(e.message))
  try {
    await page.addInitScript(() => {
      const channel = {
        id: 'fixture',
        source: 'api',
        label: 'Research',
        provider: 'messages',
        baseUrl: 'https://models.example.test/',
        models: [],
        reports: [],
        model: '',
        discovery: 'manual',
        ready: false,
        hasKey: true,
      }
      window.keaDesktop = {
        subscribe() {},
        async invoke(method, p) {
          if (method === 'state')
            return {
              channels: [channel],
              active: null,
              version: 'test',
              protection: 'failures',
              cc: { items: [], skipped: 0, status: 'absent' },
            }
          if (method === 'lookup') {
            if (p.model === 'slow')
              return new Promise((resolve) => {
                window.resolveSlow = () =>
                  resolve({ id: p.model, context_window: 777000, max_output: 1000 })
              })
            if (p.model === 'known')
              return {
                id: p.model,
                context_window: 128000,
                max_output: 8100,
                context_window_source: 'catalog',
                max_output_source: 'catalog',
                pricing: { source: 'catalog', input: 0.5, output: 2.5, cache_read: 0.2 },
              }
            return { id: p.model }
          }
          throw Error('Unexpected action')
        },
      }
    })
    await page.goto(pathToFileURL(join(__dirname, '../desktop/connection/index.html')).href)
    await page.getByRole('button', { name: 'Settings for Research' }).click()
    const dialog = page.locator('#configure')
    const input = page.locator('#model-id')
    const details = page.locator('#model-facts')
    const missing = page.locator('#manual-limits')
    await input.fill('slow')
    await page.waitForFunction(() => typeof window.resolveSlow === 'function')
    await input.fill('private-alias')
    await missing.waitFor()
    assert(await page.locator('#max-output').evaluate((el) => el.required))
    assert(!(await page.locator('#context-window').evaluate((el) => el.required)))
    await page.locator('#max-output').fill('6400')
    await page.evaluate(async () => {
      window.resolveSlow()
      await new Promise(requestAnimationFrame)
    })
    assert(await missing.isVisible())
    assert(!(await details.textContent()).includes('777,000'))
    await input.fill('known')
    await details.getByText('128,000', { exact: true }).waitFor()
    assert(await missing.isHidden())
    assert(await page.locator('#max-output').isDisabled())
    assert.match(await details.textContent(), /Input \$0\.5/)
    assert(await dialog.evaluate((el) => el.scrollWidth <= el.clientWidth))
    if (process.env.KEA_SCREENSHOTS)
      await page.screenshot({ path: join(process.env.KEA_SCREENSHOTS, 'settings-compact.png') })
    await input.fill('private-alias')
    await missing.waitFor()
    assert.equal(await page.locator('#max-output').inputValue(), '6400')
    await dialog.getByRole('button', { name: 'Cancel' }).click()
    await dialog.waitFor({ state: 'hidden' })
    assert.deepEqual(errors, [])
    console.log(
      'PASS desktop settings · narrow screen · late lookup · alias draft · automatic limits',
    )
  } finally {
    await page.close()
  }
}
