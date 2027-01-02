// Only the Rust service can create a surface. Each task gets its own volatile
// partition, no preload, no user browser cookies, and no application IPC.
import { webLink } from './policy.mjs'
import { operate } from './surface-actions.mjs'

const size = { width: 1180, height: 760 }
const closed = { error: 'This background window is closed. Open it again with browse.' }

export function allowedPage(url, root) {
  const link = webLink(url)
  if (!link || !root) return false
  const site = new URL(link)
  const local = new URL(root)
  // Match the port even for DNS aliases of this session's private origin.
  return !local.port || site.port !== local.port
}

export function createSurfaces(BrowserWindow, session, localFixture) {
  const active = new Map()

  function close(id) {
    const win = active.get(id)
    active.delete(id)
    if (win && !win.isDestroyed()) win.destroy()
  }

  function make(id, root) {
    // A fresh in-memory partition also prevents registering handlers on
    // another task's Session after an expired or failed navigation.
    const profile = session.fromPartition('kea-web-' + crypto.randomUUID(), { cache: false })
    if (localFixture) {
      profile.protocol.handle(
        'https',
        () =>
          new Response(localFixture, {
            headers: { 'Content-Type': 'text/html; charset=utf-8' },
          }),
      )
    }
    profile.setPermissionCheckHandler(() => false)
    profile.setPermissionRequestHandler((_page, _permission, respond) => respond(false))
    profile.setDevicePermissionHandler(() => false)
    profile.on('will-download', (event) => event.preventDefault())
    profile.webRequest.onBeforeRequest((details, callback) => {
      const embedded =
        !['mainFrame', 'subFrame'].includes(details.resourceType) &&
        /^(?:data|blob):/.test(details.url)
      const socket =
        /^wss?:/.test(details.url) && allowedPage(details.url.replace(/^ws/, 'http'), root)
      callback({ cancel: !embedded && !socket && !allowedPage(details.url, root) })
    })
    const win = new BrowserWindow({
      ...size,
      useContentSize: true,
      show: false,
      focusable: false,
      skipTaskbar: true,
      webPreferences: {
        session: profile,
        // A hidden Windows HWND can stop presenting frames on software-only
        // desktops. Keep the page compositor independent of window visibility.
        offscreen: process.platform === 'win32',
        sandbox: true,
        contextIsolation: true,
        nodeIntegration: false,
        webSecurity: true,
        webviewTag: false,
        allowRunningInsecureContent: false,
        disableDialogs: true,
        backgroundThrottling: false,
        navigateOnDragDrop: false,
      },
    })
    active.set(id, win)
    win.once('closed', () => {
      if (active.get(id) === win) active.delete(id)
      if (localFixture) profile.protocol.unhandle('https')
      void profile.clearStorageData().catch(() => {})
      void profile.closeAllConnections().catch(() => {})
    })
    const contents = win.webContents
    contents.setAudioMuted(true)
    contents.setWindowOpenHandler(() => ({ action: 'deny' }))
    contents.on('will-attach-webview', (event) => event.preventDefault())
    contents.on('will-navigate', (event, url) => {
      if (!allowedPage(url, root)) event.preventDefault()
    })
    contents.on('will-prevent-unload', (event) => event.preventDefault())
    contents.on('render-process-gone', () => close(id))
    return win
  }

  async function run(id, command, root) {
    if (!root || !/^[0-9a-f]{32}$/.test(id)) return closed
    let win = active.get(id)
    if (command.action === 'browse') {
      if (!allowedPage(command.value, root))
        return { error: 'Use an HTTP(S) page outside the Kea service.' }
      if (!win) {
        win = make(id, root)
        // Bootstrap the renderer before waiting for the first protocol reply.
        await win.loadURL('about:blank')
        const link = win.webContents.debugger
        link.attach('1.3')
        await link.sendCommand('Page.enable')
        await link.sendCommand('Page.setInterceptFileChooserDialog', { enabled: true })
        await link.sendCommand('Emulation.setDeviceMetricsOverride', {
          ...size,
          deviceScaleFactor: 1,
          mobile: false,
        })
        await link.sendCommand('Emulation.setFocusEmulationEnabled', { enabled: true })
      }
      await win.loadURL(command.value)
    } else if (command.window !== 'web') return closed
    if (!win || active.get(id) !== win || win.isDestroyed()) return closed
    return operate(win.webContents, command, size)
  }

  return {
    async run(id, command, root) {
      try {
        return await run(id, command, root)
      } catch {
        close(id)
        return { error: 'The page could not be opened. Check the address or use a native window.' }
      }
    },
    close,
    closeAll() {
      for (const id of active.keys()) close(id)
    },
  }
}
