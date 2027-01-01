'use strict'

// Workspace previews and public URLs always run in separate clean contexts.
const { chromium } = require('playwright-core')
const { readFileSync } = require('node:fs')
const direct = process.env.KEA_DIRECT === '1'
const origin = 'https://workspace.invalid'
const types = {
  html: 'text/html',
  js: 'text/javascript',
  mjs: 'text/javascript',
  css: 'text/css',
  json: 'application/json',
  svg: 'image/svg+xml',
  xml: 'application/xml',
  webmanifest: 'application/manifest+json',
  csv: 'text/csv',
}
const policy = [
  "default-src 'none'",
  "script-src 'self' 'unsafe-inline'",
  "style-src 'self' 'unsafe-inline'",
  "img-src 'self' data: blob:",
  "font-src 'self' data:",
  "media-src 'self' data: blob:",
  "connect-src 'self'",
  "frame-src 'self'",
  "base-uri 'none'",
  "form-action 'self'",
].join('; ')

function pathAt(url) {
  const address = new URL(url, origin)
  if (address.origin !== origin || address.username || address.password)
    throw Error('Outside workspace')
  const file = decodeURIComponent(address.pathname).slice(1)
  return file === '' || file.endsWith('/') ? file + 'index.html' : file
}

function localUrl(path) {
  if (/^[a-z][a-z0-9+.-]*:|^\/\/|\\/i.test(path)) throw Error('Use a relative workspace path')
  const url = new URL(path, origin)
  pathAt(url)
  return url.href
}

function onlineUrl(value) {
  const url = new URL(value)
  if (
    !['https:', 'http:'].includes(url.protocol) ||
    url.username ||
    url.password ||
    (!direct && url.port)
  )
    throw Error('Use a public web address')
  return url.href
}
async function act(page, step, online) {
  const el = step.selector && page.locator(step.selector)
  switch (step.action) {
    case 'click':
      return el.click()
    case 'fill':
      return el.fill(step.value)
    case 'press':
      return el ? el.press(step.value) : page.keyboard.press(step.value)
    case 'hover':
      return el.hover()
    case 'select':
      return el.selectOption(step.value)
    case 'check':
      return el.check()
    case 'uncheck':
      return el.uncheck()
    case 'wait':
      return el.waitFor({ state: 'visible' })
    case 'scroll':
      return el.scrollIntoViewIfNeeded()
    case 'goto':
      return page.goto(online ? onlineUrl(step.value) : localUrl(step.value), {
        waitUntil: 'domcontentloaded',
      })
    case 'expect':
      return page.getByText(step.value, { exact: false }).first().waitFor({ state: 'visible' })
  }
  throw Error('Unsupported action')
}

function inspect() {
  const cut = (str, n = 96) =>
    String(str || '')
      .replace(/\s+/g, ' ')
      .slice(0, n)
  const controls = []
  for (const el of document.querySelectorAll(
    'input,button,textarea,a[href],select,[role="button"],[contenteditable]',
  )) {
    const box = el.getBoundingClientRect()
    if (!box.width || !box.height) continue
    controls.push({
      tag: el.localName,
      id: cut(el.id) || undefined,
      name: cut(
        el.getAttribute('aria-label') || el.innerText || el.getAttribute('placeholder') || el.name,
      ),
      disabled: el.disabled || undefined,
      x: Math.round(box.x),
      y: Math.round(box.y),
    })
    if (controls.length === 24) break
  }
  return {
    title: cut(document.title),
    text: cut(document.body?.innerText, 5000),
    overflowX: Math.max(0, document.documentElement.scrollWidth - innerWidth),
    pageHeight: document.documentElement.scrollHeight,
    controls,
  }
}

async function observe({ files, plan }) {
  const { width = 1200, height = 800, path = 'index.html', actions = [], delay = 150 } = plan
  const online = !!plan.url
  if (online && Object.keys(files).length) throw Error('Web session cannot contain local files')
  const first = online ? onlineUrl(plan.url) : localUrl(path)
  const proxy = online
    ? process.env.KEA_BROWSER_PROXY ||
      (process.env.KEA_RELAY && (await require(process.env.KEA_RELAY).start()))
    : null
  if (online && !direct && !proxy) throw Error('Web session unavailable')
  if (!online && !Object.hasOwn(files, pathAt(first)))
    throw Error('No such file. Choose an entry in the current workspace.')
  const executablePath = process.env.KEA_CHROMIUM
  if (
    !direct &&
    process.platform === 'linux' &&
    (require('node:os').hostname() !== 'kea-browser' || !executablePath)
  )
    throw Error('Linux browser isolation is required.')
  const browser = await chromium.launch({
    executablePath,
    ...(proxy && { proxy: { server: proxy, bypass: '<-loopback>' } }),
    // On Linux the whole worker is in a separate bwrap user, mount, PID and network namespace.
    chromiumSandbox: direct || process.platform !== 'linux',
    args: [
      '--disable-background-networking',
      '--disable-sync',
      '--disable-default-apps',
      '--no-first-run',
      ...(direct ? [] : ['--host-resolver-rules=MAP * ~NOTFOUND, EXCLUDE 127.0.0.1']),
      '--disable-quic',
      '--disable-gpu',
      '--disable-dev-shm-usage',
      '--disable-features=WebRtcHideLocalIpsWithMdns',
      '--force-webrtc-ip-handling-policy=disable_non_proxied_udp',
    ],
    timeout: 7000,
  })
  try {
    const ctx = await browser.newContext({
      viewport: { width, height },
      locale: 'zh-CN',
      serviceWorkers: 'block',
      acceptDownloads: false,
      javaScriptEnabled: true,
      permissions: [],
      reducedMotion: 'reduce',
    })
    ctx.setDefaultTimeout(2200)
    ctx.setDefaultNavigationTimeout(online ? 12000 : 4000)
    const issues = []
    const report = (issue) => {
      if (issues.length < 10) issues.push(String(issue).slice(0, 260))
    }
    const denied = async (route) => {
      report('Blocked an external or unsupported request')
      await route.abort('blockedbyclient').catch(() => {})
    }
    await ctx.route('**/*', async (route) => {
      const req = route.request()
      if (online) {
        try {
          onlineUrl(req.url())
        } catch {
          return denied(route)
        }
        return route.continue()
      }
      let file
      try {
        file = pathAt(req.url())
      } catch {
        return denied(route)
      }
      if (req.method() !== 'GET') return denied(route)
      if (!Object.hasOwn(files, file)) {
        if (file !== 'favicon.ico') report('Missing file: ' + file)
        return route.fulfill({ status: 404, contentType: 'text/plain', body: 'File not found' })
      }
      const ext = file.split('.').pop()
      await route.fulfill({
        status: 200,
        contentType: (Object.hasOwn(types, ext) ? types[ext] : 'text/plain') + '; charset=utf-8',
        headers: {
          'Content-Security-Policy': policy,
          'Referrer-Policy': 'no-referrer',
          'X-Content-Type-Options': 'nosniff',
          'Cache-Control': 'no-store',
        },
        body: files[file],
      })
    })
    if (!direct && ctx.routeWebSocket)
      await ctx.routeWebSocket(/.*/, (ws) => {
        report('Blocked WebSocket')
        void ws.close()
      })
    const page = await ctx.newPage()
    ctx.on('page', (other) => {
      if (other !== page) {
        report('Blocked popup')
        void other.close().catch(() => {})
      }
    })
    page.on('pageerror', (e) => report(e.message))
    page.on('console', (m) => {
      if (m.type() === 'error' || m.type() === 'warning') report(m.type() + ': ' + m.text())
    })
    page.on('dialog', (d) => {
      report('Dialog: ' + d.message())
      void d.dismiss().catch(() => {})
    })
    await page.goto(first, { waitUntil: online ? 'domcontentloaded' : 'load' })
    let completed = 0,
      error
    for (const step of actions) {
      try {
        await act(page, step, online)
        completed++
      } catch (e) {
        error = String(e.message).split('\n')[0].slice(0, 260)
        break
      }
    }
    await page.waitForTimeout(delay)
    let location
    try {
      location = online ? onlineUrl(page.url()) : pathAt(page.url())
    } catch {
      throw Error('Navigation left the workspace')
    }
    const dom = await page.evaluate(inspect)
    // Keep untrusted DOM results separate from host observations.
    const result = {
      path: location,
      viewport: { width, height },
      completed,
      error,
      issues,
      dom: JSON.stringify(dom).length <= 11000 ? dom : { error: 'Page summary too large' },
    }
    if (plan.screenshot !== false) {
      for (const quality of [72, 44, 24, 12]) {
        const jpeg = await page.screenshot({ type: 'jpeg', quality, scale: 'css', timeout: 2500 })
        if (jpeg.length <= 53500) {
          result.jpeg = jpeg.toString('base64')
          break
        }
      }
      if (!result.jpeg) report('Screenshot over limit. Retry at a narrower viewport.')
    }
    return result
  } finally {
    await browser.close()
  }
}
if (require.main === module) {
  observe(JSON.parse(readFileSync(0, 'utf8'))).then(
    (result) => process.stdout.write(JSON.stringify(result)),
    (e) =>
      process.stdout.write(
        JSON.stringify({ error: String(e.message).split('\n')[0].slice(0, 260) }),
      ),
  )
}
module.exports = { observe }
