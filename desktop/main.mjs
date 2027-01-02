import {
  app,
  BrowserWindow,
  dialog,
  ipcMain,
  Menu,
  protocol,
  safeStorage,
  session,
  shell,
} from 'electron'
import { join, resolve } from 'node:path'
import { readFile } from 'node:fs/promises'
import { startAccounts } from './accounts/index.mjs'
import { chatPage, fromTop, webLink } from './main/policy.mjs'
import { localService } from './main/service.mjs'

const folder = import.meta.dirname
// Disabling file: privileges also disables direct navigation inside ASAR.
// Resolve a fixed manifest inside the settings partition, with no filesystem URL.
protocol.registerSchemesAsPrivileged([
  { scheme: 'kea', privileges: { standard: true, secure: true } },
])
const settingsRoot = 'kea://settings/'
const settingsUrl = settingsRoot + 'connection/index.html'
const assets = new Map([
  ['connection/index.html', 'text/html; charset=utf-8'],
  ['connection/settings.css', 'text/css; charset=utf-8'],
  ['connection/settings.js', 'text/javascript; charset=utf-8'],
  ['build/generated/kea.svg', 'image/svg+xml'],
])
async function settingsResource(request) {
  const path = request.url.slice(settingsRoot.length)
  if (request.method !== 'GET' || !request.url.startsWith(settingsRoot) || !assets.has(path))
    return new Response(null, { status: 404 })
  return new Response(await readFile(join(folder, path)), {
    headers: {
      'Content-Type': assets.get(path),
      'X-Content-Type-Options': 'nosniff',
      'Cache-Control': 'no-store',
    },
  })
}
const trustedSettings = (url) => url === settingsUrl || url.startsWith(settingsUrl + '#')
const resourcesPath = app.isPackaged
  ? process.resourcesPath
  : resolve(folder, '../.cache/desktop/app/runtime', process.platform + '-' + process.arch)
const preferences = {
  sandbox: true,
  contextIsolation: true,
  nodeIntegration: false,
  webviewTag: false,
  webSecurity: true,
  allowRunningInsecureContent: false,
  navigateOnDragDrop: false,
}
let settings, chat, accounts, closing
const service = localService(resourcesPath, () => {
  if (closing) return
  dialog.showErrorBox(
    'Kea',
    'The local service stopped. Reopen Kea to reconnect to your conversations.',
  )
  app.quit()
})
const trustedChat = (url) => chatPage(url, service.url)

function restrictContents(contents, allowed) {
  contents.on('will-navigate', (event, url) => {
    if (!allowed(url)) event.preventDefault()
  })
  contents.on('will-redirect', (event) => event.preventDefault())
  contents.on('will-attach-webview', (event) => event.preventDefault())
  contents.setWindowOpenHandler(() => ({ action: 'deny' }))
  contents.on('context-menu', (_event, params) => {
    const menu = []
    const link = webLink(params.linkURL)
    if (link) menu.push({ label: 'Open in Browser', click: () => openLink(link) })
    if (params.isEditable) menu.push({ role: 'cut' })
    if (params.selectionText || params.isEditable) menu.push({ role: 'copy' })
    if (params.isEditable) menu.push({ role: 'paste' }, { role: 'selectAll' })
    if (menu.length)
      Menu.buildFromTemplate(menu).popup({ window: BrowserWindow.fromWebContents(contents) })
  })
}

function secureSession(partition) {
  const ses = session.fromPartition(partition, { cache: false })
  if (partition === 'settings') ses.protocol.handle('kea', settingsResource)
  ses.setPermissionRequestHandler((_source, _permission, callback) => callback(false))
  ses.setPermissionCheckHandler(() => false)
  ses.on('will-download', (event, item) => {
    if (partition !== 'chat' || !service.url || !item.getURL().startsWith('blob:' + service.url)) {
      event.preventDefault()
      return
    }
    // Keep Chromium's native save dialog. A project can never choose a local destination.
    item.setSaveDialogOptions({ title: 'Save project file', showOverwriteConfirmation: true })
  })
}

function reveal(window) {
  if (window.isMinimized()) window.restore()
  window.show()
  window.focus()
}

function showSettings() {
  if (settings) return reveal(settings)
  const win = (settings = new BrowserWindow({
    title: 'Kea Settings',
    width: 980,
    height: 730,
    minWidth: 560,
    minHeight: 470,
    autoHideMenuBar: true,
    backgroundColor: '#f8f9fb',
    show: false,
    webPreferences: {
      ...preferences,
      partition: 'settings',
      preload: join(folder, 'preload-settings.cjs'),
    },
  }))
  restrictContents(win.webContents, trustedSettings)
  win.on('closed', () => {
    settings = undefined
  })
  win.once('ready-to-show', () => reveal(win))
  return win.loadURL(settingsUrl)
}

async function showChat(url = service.url) {
  if (!service.url || url !== service.url) throw new Error('Reconnect to Kea before opening chat.')
  if (chat && trustedChat(chat.webContents.getURL())) return reveal(chat)
  const win = (chat = new BrowserWindow({
    title: 'Kea',
    width: 1240,
    height: 840,
    minWidth: 420,
    minHeight: 420,
    autoHideMenuBar: true,
    backgroundColor: '#ffffff',
    show: false,
    webPreferences: {
      ...preferences,
      partition: 'chat',
      preload: join(folder, 'preload-chat.cjs'),
    },
  }))
  restrictContents(win.webContents, trustedChat)
  // The authenticated Rust host fills about:blank with a file viewer using
  // text nodes and media blobs. No project path becomes a navigation URL.
  win.webContents.setWindowOpenHandler(({ url }) => {
    if (url !== 'about:blank' || !trustedChat(win.webContents.getURL())) return { action: 'deny' }
    return {
      action: 'allow',
      overrideBrowserWindowOptions: {
        width: 920,
        height: 720,
        autoHideMenuBar: true,
        webPreferences: { ...preferences, preload: '', partition: 'chat' },
      },
    }
  })
  win.webContents.on('did-create-window', (viewer) =>
    restrictContents(viewer.webContents, () => false),
  )
  win.on('closed', () => {
    if (chat === win) chat = undefined
  })
  win.once('ready-to-show', () => reveal(win))
  try {
    await win.loadURL(url)
  } catch {
    win.destroy()
    throw new Error('Could not load chat. Reconnect in Settings.')
  }
}

function openLink(url) {
  const target = webLink(url)
  if (!target) throw new Error('Choose an HTTP or HTTPS link without credentials.')
  return shell.openExternal(target)
}

function notify(event) {
  if (settings && trustedSettings(settings.webContents.getURL()))
    settings.webContents.send('kea:changed', event)
}

function focusApp() {
  const window = settings || chat
  if (window) reveal(window)
}

async function bootstrap() {
  secureSession('settings')
  secureSession('chat')
  const actions = [
    { label: 'Settings…', accelerator: 'CmdOrCtrl+,', click: showSettings },
    { type: 'separator' },
    { role: 'quit' },
  ]
  Menu.setApplicationMenu(
    Menu.buildFromTemplate([
      { label: 'Kea', submenu: [{ role: 'about' }, { type: 'separator' }, ...actions] },
      { role: 'editMenu' },
      {
        label: 'View',
        submenu: [
          { role: 'reload' },
          { role: 'resetZoom' },
          { role: 'zoomIn' },
          { role: 'zoomOut' },
          { role: 'togglefullscreen' },
        ],
      },
      { role: 'windowMenu' },
    ]),
  )
  ipcMain.handle('kea:accounts', (event, method, params) => {
    if (!fromTop(event, settings, trustedSettings))
      throw new Error('Open Settings to manage accounts.')
    return accounts.invoke(method, params)
  })
  ipcMain.handle('kea:settings', (event) => {
    if (!fromTop(event, chat, trustedChat))
      throw new Error('Open the Kea window to change settings.')
    return showSettings()
  })
  ipcMain.handle('kea:link', (event, url) => {
    if (!fromTop(event, chat, trustedChat)) throw new Error('Open the link from the Kea window.')
    return openLink(url)
  })
  accounts = await startAccounts({
    app,
    safeStorage,
    shell,
    resourcesPath,
    userData: app.getPath('userData'),
    startServer: service.startServer,
    sendServer: service.sendServer,
    stopServer: service.stopServer,
    onModelChange: service.onModelChange,
    showChat,
    closeChat: () => chat?.close(),
    showSettings,
    closeSettings: () => settings?.close(),
    notify,
  })
  await accounts.ready()
}

if (!app.requestSingleInstanceLock()) app.quit()
else {
  app.setAppUserModelId('com.mushantech.kea')
  app.enableSandbox()
  app.on('second-instance', focusApp)
  app.on('activate', focusApp)
  app.on('window-all-closed', () => app.quit())
  app.on('before-quit', (event) => {
    if (closing) return
    event.preventDefault()
    closing = true
    Promise.allSettled([
      service.stopServer(),
      Promise.resolve().then(() => accounts?.close()),
    ]).then(() => app.quit())
  })
  app
    .whenReady()
    .then(bootstrap)
    .catch((error) => {
      console.error('Failed to initialize Kea', error.name, error.code, error.errno)
      dialog.showErrorBox(
        'Kea',
        'Kea could not open. Close other Kea windows and reopen the app. Your profile is preserved.',
      )
      app.quit()
    })
}
