import { execFile } from 'node:child_process'
import { randomUUID } from 'node:crypto'
import { join } from 'node:path'
import { createSurfaces } from './surface.mjs'

// Only the built-in Settings page can invoke these operations. The helper
// reads a fixed request, without a user-provided executable, URL or script.
function permissions(resources, action) {
  return new Promise((resolve, reject) => {
    const executable = join(resources, 'bin', 'kea-input')
    const child = execFile(
      executable,
      [],
      { timeout: 15000, maxBuffer: 16384 },
      (error, stdout) => {
        try {
          if (error) throw error
          const result = JSON.parse(stdout)
          if (result.backend !== 'macOS') throw Error()
          resolve({
            mac: true,
            input: result.input,
            screen: result.screen,
            accessibility: result.accessibility,
          })
        } catch {
          reject(new Error('Reopen Kea to check macOS permissions again.'))
        }
      },
    )
    child.stdin.on('error', () => {})
    child.stdin.end(JSON.stringify({ action }))
  })
}

const fixture = `<!doctype html><meta charset="utf-8"><title>Kea local check</title>
<style>body {font:20px system-ui;padding:40px} input,select,button {font:inherit;padding:8px}</style>
<label>Test reference <input type="text"></label>
<label>Destination <select><option>Choose</option><option>Osaka</option></select></label>
<button>Confirm</button><p>Waiting</p>
<script>
const [ref,box] = document.querySelectorAll('input,select')
let count = 0
document.querySelector('button').onclick = () => {
  count++
  if (ref.value === 'Kea 蓝鹦鹉' && box.selectedIndex === 1 && count === 1)
    document.querySelector('p').textContent = 'Verified one submission'
}
</script>`

async function testWindow(BrowserWindow, session) {
  const id = randomUUID().replaceAll('-', '')
  const surfaces = createSurfaces(BrowserWindow, session, fixture)
  const root = 'https://kea-check.invalid/'
  const start = performance.now()
  let timer
  let stage = 'opening the browser'
  async function test() {
    const first = await surfaces.run(id, { action: 'browse', value: root }, root)
    if (first.error) throw Error()
    stage = 'reading form controls'
    if (first.controls?.length !== 3) throw Error()
    const [field, option, button] = first.controls
    const opened = performance.now()
    stage = 'checking the review targets'
    const steps = [
      { action: 'fill', element: field.element, value: 'Kea 蓝鹦鹉' },
      { action: 'fill', element: option.element, value: 'Osaka' },
      { action: 'press', element: button.element },
    ]
    const review = await surfaces.run(
      id,
      {
        action: 'reviewTargets',
        window: 'web',
        targets: steps.map(({ action, element }) => ({ action, element })),
      },
      root,
    )
    if (
      !review.stamp ||
      review.origin !== new URL(root).origin ||
      review.targets[2].label !== 'Confirm'
    )
      throw Error()
    stage = 'filling the form and capturing the result'
    const next = await surfaces.run(
      id,
      { action: 'batch', window: 'web', capture: true, steps, reviewStamp: review.stamp },
      root,
    )
    if (next.completed !== 3) throw Error()
    stage = 'checking the form receipt'
    if (!next.text?.includes('Verified one submission')) throw Error()
    stage = 'checking the screenshot'
    if (!next.jpeg?.startsWith('/9j/')) throw Error()
    return { startup: Math.round(opened - start), elapsed: Math.round(performance.now() - opened) }
  }
  try {
    return await Promise.race([
      test(),
      new Promise((_, reject) => {
        timer = setTimeout(reject, 15000)
      }),
    ])
  } catch {
    return { failedAt: stage }
  } finally {
    clearTimeout(timer)
    surfaces.closeAll()
  }
}

export function computerSettings({
  BrowserWindow,
  session,
  resourcesPath,
  shell,
  systemPreferences,
}) {
  let running
  return async (method) => {
    if (method === 'test') {
      running ??= testWindow(BrowserWindow, session).finally(() => {
        running = undefined
      })
      return running
    }
    if (method === 'status')
      return process.platform === 'darwin' ? permissions(resourcesPath, 'status') : { mac: false }
    if (process.platform === 'darwin' && ['input', 'screen'].includes(method)) {
      if (method === 'input') systemPreferences.isTrustedAccessibilityClient(true)
      else if (systemPreferences.getMediaAccessStatus('screen') === 'not-determined')
        await permissions(resourcesPath, 'request-screen')
      const pane = method === 'input' ? 'Privacy_Accessibility' : 'Privacy_ScreenCapture'
      await shell.openExternal('x-apple.systempreferences:com.apple.preference.security?' + pane)
      return
    }
    throw new Error('Choose a Computer use setting.')
  }
}
