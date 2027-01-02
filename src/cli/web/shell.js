// Only this parent can authorize access changes. Never pass the local
// transport capability or provider credentials into the editable frame.
'use strict'
const $ = (id) => document.getElementById(id)
let frame = document.querySelector('iframe')
const root = document.documentElement
const source = root.dataset.source
const headers = { 'X-KEA-Local': root.dataset.session }
delete root.dataset.session
let connected = false
let current = {}
let active = null
let port
let connection
let timer
let ready = false
let session = '',
  draft = {},
  recovery
// The desktop parent mirrors just the selected chat, unsent text and visual
// preferences. A regular browser keeps drafts scoped to the current tab.
const desktop = window.keaDesktop
let initialNotice
const state = {
  async restore() {
    if (!desktop) return
    desktop.onWarning(notify)
    const { values, warning, recovered } = await desktop.readWorkspace()
    this.values = values
    initialNotice =
      warning ||
      (recovered &&
        'Reconnected to Kea. Check interrupted work before resuming. Local access has been reset.')
  },
  read(key) {
    if (this.values) return this.values[key]
    try {
      if (key === 'last') return
      if (key === 'theme' || key === 'sidebar')
        return localStorage.getItem('kea:' + key) ?? localStorage.getItem('kea.' + key)
      return JSON.parse(sessionStorage.getItem('kea:' + key))
    } catch {}
  },
  write(key, value) {
    if (this.values) {
      this.values[key] = value
      desktop.saveDraft(key, value)
      return
    }
    try {
      if (key === 'last') return
      if (key === 'theme' || key === 'sidebar') localStorage.setItem('kea:' + key, value)
      else if (value === null) sessionStorage.removeItem('kea:' + key)
      else sessionStorage.setItem('kea:' + key, JSON.stringify(value))
    } catch {
      notify('Drafts are in memory only. Keep this tab open until they are sent.')
    }
  },
}
const drafts = new Map()
const revisions = new Map()
const queues = new Map()
// A delayed send can outlive browser user activation. Only exact queued
// messages authorized in this frame and mode may be sent after that point.
// Grants never enter workspace storage or survive a reconnect.
const queuedSends = new Map()
function savedQueue() {
  if (!queues.has(session)) {
    const items = state.read('queue:' + session)
    queues.set(session, Array.isArray(items) ? items : [])
  }
  return queues.get(session)
}
function saveQueue(items, fromUser = false) {
  if (!Array.isArray(items)) return
  const queue = []
  const ids = new Set()
  for (const item of items) {
    if (
      !item ||
      typeof item.id !== 'string' ||
      !/^[a-f0-9]{32}$/.test(item.id) ||
      ids.has(item.id) ||
      typeof item.text !== 'string' ||
      !item.text.trim()
    )
      return
    ids.add(item.id)
    queue.push({ id: item.id, text: item.text, pauseAfter: item.pauseAfter === true })
  }
  for (const [id, text] of queuedSends)
    if (!queue.some((item) => item.id === id && item.text === text)) queuedSends.delete(id)
  if (fromUser && connected && navigator.userActivation.isActive)
    for (const item of queue) queuedSends.set(item.id, item.text)
  queues.set(session, queue)
  state.write('queue:' + session, queue.length ? queue : null)
}
function editDraft() {
  if (!revisions.has(session)) {
    revisions.set(session, state.read('revision:' + session) || null)
  }
  return revisions.get(session)
}
function saveEdit(value) {
  if (
    value !== null &&
    !(value && ['at', 'head', 'text', 'operation'].every((k) => typeof value[k] === 'string'))
  )
    return
  const data = value && {
    at: value.at,
    head: value.head,
    text: value.text,
    operation: value.operation,
  }
  revisions.set(session, data)
  state.write('revision:' + session, data)
}
function draftOf(id) {
  if (!drafts.has(id)) {
    drafts.set(id, state.read('composer:' + id) || {})
  }
  return drafts.get(id)
}
function save(next) {
  const changed = Boolean(next.text) !== Boolean(draft.text)
  draft = next
  drafts.set(session, next)
  state.write('composer:' + session, next.text ? next : null)
  if (changed) sidebar.render()
}
function notify(message) {
  clearTimeout(timer)
  $('notice').hidden = !message
  $('notice').textContent = message
  if (message) timer = setTimeout(() => notify(''), 6500)
}
// Re-evaluate the page source on reload. A previously bundled workspace
// may have acquired its first personal edit while this chat was running.
const initialRevision = root.dataset.revision
let latestRevision = initialRevision,
  dismissedRevision,
  inspecting = false
async function checkInterface() {
  if (!initialRevision || inspecting || document.hidden) return
  inspecting = true
  try {
    const response = await api('interface', null, AbortSignal.timeout(5000))
    const { revision } = await response.json()
    if (!revision) return
    latestRevision = revision
    $('update').hidden = revision === initialRevision || revision === dismissedRevision
  } catch {
    // This optional check must never interrupt streaming or submit a request.
  } finally {
    inspecting = false
  }
}
$('later').onclick = () => {
  dismissedRevision = latestRevision
  $('update').hidden = true
}
$('refresh').onclick = () => location.reload()
if (initialRevision) {
  setInterval(checkInterface, 4000)
  addEventListener('focus', checkInterface)
  document.addEventListener('visibilitychange', checkInterface)
}
function waitForConnection(delay, signal) {
  return new Promise((resolve) => {
    function wake() {
      clearTimeout(timeout)
      removeEventListener('online', wake)
      signal?.removeEventListener('abort', wake)
      resolve()
    }
    const timeout = setTimeout(wake, delay)
    addEventListener('online', wake, { once: true })
    signal?.addEventListener('abort', wake, { once: true })
    if (signal?.aborted) wake()
  })
}
function transient(error) {
  return (
    error instanceof TypeError ||
    error.name === 'TimeoutError' ||
    [408, 502, 503, 504].includes(error.status)
  )
}
async function openIndex(refresh) {
  // Only retry the read. Creating a first chat is a separate operation.
  for (let delay = 500; ; delay = Math.min(delay * 2, 5000)) {
    try {
      await refresh()
      notify('')
      return
    } catch (error) {
      if (!transient(error)) throw error
      notify('Connecting to Kea… Your chats will open when the local service responds.')
      await waitForConnection(delay)
    }
  }
}
async function api(path, body, signal) {
  const options = { headers, signal, cache: 'no-store', redirect: 'error', credentials: 'omit' }
  if (body)
    Object.assign(options, {
      method: 'POST',
      headers: { ...headers, 'Content-Type': 'application/json' },
      body: JSON.stringify(body),
    })
  // Only replay a submission with a stable server-side idempotency key.
  // A reconnect cannot create another request or change its permissions.
  const retryable =
    path === 'action/' + session &&
    ['send', 'steer', 'revise', 'resume'].includes(body?.kind) &&
    /^[a-f0-9]{32}$/.test(body.id)
  const original = { session, port, settings: JSON.stringify(current) }
  const checking = 'Checking whether your message reached Kea…'
  let res
  for (let i = 0; ; i++) {
    try {
      if (!signal && (retryable || (!body && path === 'sessions')))
        options.signal = AbortSignal.timeout(15000)
      res = await fetch('/api/' + path, options)
      if (!res.ok) {
        const detail = await res.json().catch(() => null)
        throw Object.assign(
          Error(detail?.error || 'Local request failed. Check Kea and try again.'),
          {
            status: res.status,
          },
        )
      }
      if (i && $('notice').textContent === checking) notify('')
      return res
    } catch (error) {
      if (!transient(error) || !retryable || i >= 3) throw error
      notify(checking)
      await waitForConnection(400 * 2 ** i)
      if (
        original.session !== session ||
        original.port !== port ||
        body.access !== current.access ||
        original.settings !== JSON.stringify(current)
      )
        throw error
    }
  }
}
const post = (message) => port?.postMessage(message)
function accept(event) {
  if (event.kind === 'completed' || event.kind === 'error') checkInterface()
  if (event.kind === 'settings' || event.kind === 'snapshot') {
    queuedSends.clear()
    for (const key of ['session', 'model', 'access', 'effort', 'work', 'channelId'])
      current[key] = event[key]
    if (event.kind === 'snapshot') {
      connected = true
      active = event.active
      if (
        draft.id &&
        event.history.some(
          (e) =>
            (e.id === draft.id &&
              (e.status !== 'running' || e.events?.some((v) => v.kind === 'session'))) ||
            e.events?.some((v) => v.kind === 'steer' && v.id === draft.id),
        )
      )
        save({})
      event.draft = draft.text || ''
      // A lost stream may hide the start receipt. Match by ID, never by text.
      const ids = new Set(event.history.map((entry) => entry.id))
      const queue = savedQueue()
      event.queue = queue.filter((item) => !ids.has(item.id))
      if (queue.length !== event.queue.length) saveQueue(event.queue)
      const edit = editDraft()
      // An optimistic snapshot can precede the project lock. Only a saved
      // session receipt or terminal entry consumes the pending edit.
      const matched =
        edit && event.history.find((e) => e.id === edit.operation && e.request === edit.text)
      if (
        matched &&
        (matched.status !== 'running' || matched.events?.some((e) => e.kind === 'session'))
      )
        saveEdit(null)
      event.editDraft = matched ? null : editDraft()
      notify(initialNotice || '')
      initialNotice = ''
    }
  } else if (event.kind === 'steer') {
    if (draft.id === event.id) save({})
  } else if (event.kind === 'session') {
    if (draft.id === active) save({})
    if (active && editDraft()?.operation === active) saveEdit(null)
  } else if (event.kind === 'start') {
    active = event.id
    if (savedQueue().some((item) => item.id === event.id))
      saveQueue(savedQueue().filter((item) => item.id !== event.id))
  } else if (event.kind === 'completed' || event.kind === 'error') {
    if (event.preflight) initialNotice = event.message
    active = null
  }
  if (
    ['snapshot', 'start', 'completed', 'error'].includes(event.kind) ||
    (event.kind === 'result' && event.name === 'sessions')
  )
    sidebar.sync()
  post(event)
}
async function follow(signal) {
  // Reconnect by reading a fresh, atomic snapshot. Never repeat a POST.
  let delay = 600
  while (!signal.aborted) {
    // Each idle stream emits a newline every 15 seconds. Even a socket
    // that never closes must release its reader if those heartbeats stop.
    const stream = new AbortController()
    const attempt = AbortSignal.any([signal, stream.signal])
    let watchdog
    function heartbeat() {
      clearTimeout(watchdog)
      watchdog = setTimeout(() => stream.abort(), 45000)
    }
    try {
      heartbeat()
      const response = await api('stream/' + session, null, attempt)
      if (signal.aborted) return
      const decoder = new TextDecoder()
      let tail = ''
      const reader = response.body.getReader()
      while (!signal.aborted) {
        const { value, done } = await reader.read()
        if (done) break
        if (attempt.aborted) break
        heartbeat()
        delay = 600
        tail += decoder.decode(value, { stream: true })
        let nl
        while ((nl = tail.indexOf('\n')) >= 0) {
          const line = tail.slice(0, nl)
          tail = tail.slice(nl + 1)
          if (line) accept(JSON.parse(line))
        }
      }
    } catch {
      // A failed read or missed heartbeat is recovered from a fresh snapshot.
    } finally {
      clearTimeout(watchdog)
      stream.abort()
    }
    if (signal.aborted) return
    connected = false
    notify('Reconnecting to the local session…')
    post({ kind: 'disconnected' })
    await waitForConnection(delay, signal)
    delay = Math.min(delay * 2, 5000)
  }
}
function reconnect() {
  connection?.abort()
  connection = new AbortController()
  follow(connection.signal)
}
function authorize(steering = false, queued = false) {
  if (!connected) throw Error('Reconnect before sending.')
  if (!steering && active) throw Error('A task is running. Your draft is saved.')
  // Access is granted once by the trusted host when the user changes mode.
  // An editable page still cannot silently submit from a timer on page load.
  if (source !== 'builtin' && !queued && !navigator.userActivation.isActive)
    throw Error('Send from the chat input.')
}
async function act(message) {
  if (!message || typeof message !== 'object') return
  const target = session
  if (message.kind === 'sessions' || message.kind === 'navigationReady')
    return sessionApi(message, port)
  if (message.kind === 'toolbar') {
    // Older personal pages expect controls outside the frame.
    $('recovery').hidden = false
    return
  }
  if (message.kind === 'queue') return saveQueue(message.items, true)
  if (message.kind === 'editDraft') return saveEdit(message.value)
  if (message.kind === 'preference') return sidebar.preference(message.key, message.value)
  if (message.kind === 'draft' && typeof message.text === 'string') {
    if (message.text !== draft.text) save({ text: message.text })
    return
  }
  if (!['send', 'steer', 'stop'].includes(message.kind)) return
  try {
    if (!connected) throw Error('Reconnect before sending.')
    if (message.kind === 'stop') {
      if (active && active === message.id)
        await api('action/' + target, { kind: 'stop', id: active })
      return
    }
    if (
      typeof message.text !== 'string' ||
      !message.text.trim() ||
      !/^[0-9a-f]{32}$/.test(message.id)
    )
      throw Error('Enter a message first.')
    const steering = message.kind === 'steer'
    authorize(steering, !steering && queuedSends.get(message.id) === message.text)
    queuedSends.delete(message.id)
    if (steering && (!active || active !== message.target))
      throw Error('This reply has ended. Send your draft as a new message.')
    // Sending a follow-up must never replace a separate composer draft.
    if (!savedQueue().some((item) => item.id === message.id && item.text === message.text))
      save({ text: message.text, id: message.id })
    await api('action/' + target, {
      kind: message.kind,
      ...(steering && { target: active }),
      id: message.id,
      text: message.text,
      access: current.access,
    })
  } catch (error) {
    if (target !== session) return
    notify(error.message)
    post({ kind: 'rejected', id: message.id, message: error.message })
    if (transient(error)) reconnect()
  }
}
addEventListener('message', (event) => {
  if (
    event.source !== frame.contentWindow ||
    event.origin !== 'null' ||
    event.data !== 'kea:connect' ||
    !event.ports[0]
  )
    return
  queuedSends.clear()
  port?.close()
  const channel = event.ports[0]
  port = channel
  channel.onmessage = (e) => {
    if (port === channel) act(e.data)
  }
  ready = true
  sidebar.render()
  $('recovery').hidden = true
  reconnect()
})
function select(id, carry = false) {
  const move = carry && !draft.id && !active && draft.text && !draftOf(id).text ? draft.text : ''
  if (move) save({})
  connection?.abort()
  queuedSends.clear()
  port?.close()
  port = null
  active = null
  current = {}
  connected = ready = false
  session = id
  draft = draftOf(id)
  if (move) save({ text: move })
  const next = frame.cloneNode(false)
  next.removeAttribute('src')
  frame.replaceWith(next)
  frame = next
  frame.src = '/' + source + '/index.html'
  clearTimeout(recovery)
  recovery = setTimeout(() => {
    if (!ready) $('recovery').hidden = false
  }, 3000)
}
const sidebar = createNavigation({ api, select, notify, draftOf, post, state })
const sessionApi = createSessionApi({
  api,
  sidebar,
  authorize,
  inspect: (view) => post({ kind: 'inspect', view }),
  current: () => ({ session, access: current.access, port }),
})
sidebar.init(openIndex).catch((e) => {
  notify(e.message)
  $('recovery').hidden = false
})
addEventListener('pagehide', () => connection?.abort())
addEventListener('pageshow', (e) => {
  if (e.persisted && ready) reconnect()
})
