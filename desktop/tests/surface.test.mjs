import test from 'node:test'
import assert from 'node:assert/strict'
import { allowedPage, createSurfaces } from '../main/surface.mjs'
import { operate } from '../main/surface-actions.mjs'

const root = 'http://127.0.0.1:48464/'
const size = { width: 1180, height: 760 }

test('background navigation excludes the service and credential or file URLs', () => {
  for (const url of [
    root,
    'http://localhost:48464/chat',
    'https://example.org:48464/',
    'http://[::1]:48464/',
    'javascript:alert(0)',
    'file:///sample',
    'data:text/html,hello',
    'https://user:password@example.com',
    'https://example.org/\r\n',
  ])
    assert.equal(allowedPage(url, root), false)
  assert.equal(allowedPage('https://example.org/', undefined), false)
  assert.equal(allowedPage('https://example.org/', root), true)
  assert.equal(allowedPage('http://127.0.0.1:49222/', root), true)
})

test('an expired task never creates a renderer for a late action', async () => {
  const windows = createSurfaces(null, null)
  const token = 'e'.repeat(32)
  for (const action of ['type', 'screenshot', 'observe']) {
    const result = await windows.run(token, { window: 'web', action }, root)
    assert.match(result.error, /closed/)
  }
  assert.match((await windows.run(token, { action: 'browse', value: root }, root)).error, /outside/)
  windows.closeAll()
})

test('a bad final coordinate prevents the first click', async () => {
  const calls = []
  const contents = { debugger: { sendCommand: (...args) => calls.push(args) } }
  for (const invalid of [
    { action: 'move', x: 1180, y: 0 },
    { action: 'scroll', x: 1, y: -1 },
    { action: 'drag', x: 0, y: 0, endX: 400, endY: 760 },
  ]) {
    const result = await operate(
      contents,
      {
        action: 'batch',
        steps: [{ action: 'click', x: 3, y: 1 }, invalid],
      },
      size,
    )
    assert.match(result.error, /outside/)
    assert.equal(result.completed, 0)
    assert.deepEqual(calls, [])
  }
})

function page(examine) {
  const sent = []
  const contents = {
    debugger: { sendCommand: async (name, params) => sent.push([name, params]) },
    mainFrame: { routingId: 5 },
    getURL: () => 'https://example.org/',
    isLoadingMainFrame: () => false,
    executeJavaScriptInIsolatedWorld: examine,
  }
  return { contents, sent }
}

test('navigation stops the rest of the batch and reports the dispatched action', async () => {
  const { contents, sent } = page()
  let reads = 0
  contents.getURL = () => (++reads > 2 ? 'https://example.org/next' : 'https://example.org/')
  const result = await operate(
    contents,
    {
      action: 'batch',
      steps: [
        { action: 'click', x: 22, y: 23 },
        { action: 'type', value: 'skip this' },
      ],
    },
    size,
  )
  assert.match(result.error, /navigated/)
  assert.equal(result.completed, 1)
  assert.deepEqual(
    sent.map(([, params]) => params.type),
    ['mouseMoved', 'mousePressed', 'mouseReleased'],
  )
})

test('unavailable fields and stale references never fall back to the active field', async () => {
  for (const [step, result] of [
    [{ action: 'fill', element: 'w1', value: 'skip this' }, { error: 'stale' }],
    [{ action: 'type', value: 'skip this' }, { allowed: false }],
  ]) {
    const { contents, sent } = page(async () => result)
    const report = await operate(contents, step, size)
    assert.ok(report.error)
    assert.equal(report.completed, 0)
    assert.deepEqual(sent, [])
  }
})

test('a failed screenshot preserves the count and never replays the input', async () => {
  const { contents, sent } = page(async () => ({ text: 'OK' }))
  const result = await operate(contents, { action: 'click', x: 31, y: 29, capture: true }, size)
  assert.equal(result.completed, 1)
  assert.match(result.error, /capture/)
  assert.equal(sent.filter(([, params]) => params.type === 'mousePressed').length, 1)
  assert.equal(sent.at(-1)[0], 'Page.captureScreenshot')
})

test('a preflight only reports the origin and selected labels, with no value or page content', async () => {
  const step = { action: 'fill', element: 'w3', value: 'proposed text' }
  const targets = [{ role: 'text', label: 'Task' }]
  const { contents, sent } = page(async (_world, [script]) => {
    assert.doesNotMatch(script.code, /proposed text/)
    return { origin: 'https://example.org', epoch: 'doc-1', ids: ['w3'], targets }
  })
  const receipt = await operate(contents, { action: 'reviewTargets', targets: [step] }, size)
  assert.deepEqual(receipt, { origin: 'https://example.org', targets, stamp: receipt.stamp })
  assert.match(receipt.stamp, /^[a-f0-9]{64}$/)
  assert.deepEqual(sent, [])
})

test('reviewed input stops if the origin, document, target, label or coordinates changed', async () => {
  const before = {
    origin: 'https://example.org',
    epoch: 'doc-1',
    ids: ['w3'],
    targets: [{ role: 'button', label: 'Review' }],
  }
  const step = { action: 'click', x: 30, y: 39 }
  let live = before
  const { contents, sent } = page(async () => live)
  const { stamp: reviewStamp } = await operate(
    contents,
    { action: 'reviewTargets', targets: [step] },
    size,
  )
  for (const patch of [
    { origin: 'https://other.example.org' },
    { epoch: 'doc-2' },
    { ids: ['w4'] },
    { targets: [{ role: 'button', label: 'Submit' }] },
  ]) {
    live = { ...before, ...patch }
    const result = await operate(contents, { ...step, reviewStamp }, size)
    assert.match(result.error, /target changed/)
    assert.equal(result.completed, 0)
  }
  live = before
  assert.match(
    (await operate(contents, { ...step, reviewStamp, y: 45 }, size)).error,
    /target changed/,
  )
  assert.deepEqual(sent, [])
  assert.equal((await operate(contents, { ...step, reviewStamp }, size)).completed, 1)
  assert.equal(sent.filter(([, p]) => p.type === 'mousePressed').length, 1)
})
