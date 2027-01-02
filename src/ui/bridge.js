// This is the only channel needed by a custom frontend. The parent process
// authenticates transport. No localhost credentials are passed to this page.
'use strict'
window.kea = (() => {
  const listeners = new Set()
  const calls = new Map()
  const workspaceListeners = new Set()
  const emit = (event) => {
    for (const fn of workspaceListeners) fn(event)
  }
  let workspace
  let legacyHost = false
  const preview = parent === window
  const channel = new MessageChannel()
  const port = channel.port1
  const post = (value) => port.postMessage(value)
  const id = () =>
    Array.from(crypto.getRandomValues(new Uint8Array(16)), (n) =>
      n.toString(16).padStart(2, '0'),
    ).join('')
  let listening = false
  function connect() {
    if (listening) return
    listening = true
    // Let all deferred UI modules attach their listeners before sending the snapshot.
    if (document.readyState !== 'complete' && document.currentScript?.defer) {
      document.addEventListener('DOMContentLoaded', start, { once: true })
    } else start()
  }
  function start() {
    port.onmessage = ({ data }) => {
      if (data?.kind === 'workspace') workspace = data
      if (data?.kind === 'snapshot' && !workspace && !preview) {
        // Older servers draw their own toolbar around this frame.
        legacyHost = true
        document.documentElement.dataset.legacyHost = 'true'
        const status = document.getElementById('voice-status')
        if (status)
          status.textContent =
            'This tab uses an older server. Restart Kea web for updated controls and project files.'
      }
      if (['workspace', 'inspect', 'search'].includes(data?.kind)) {
        emit(data)
        return
      }
      if (data?.kind === 'response') {
        const pending = calls.get(data.token)
        if (!pending) return
        calls.delete(data.token)
        clearTimeout(pending.timer)
        if (data.error) pending.reject(Error(data.error))
        else {
          pending.resolve(data.value)
          // Let calling code consume its receipt before the parent replaces this page.
          if (data.navigate)
            queueMicrotask(() => post({ kind: 'navigationReady', token: data.token }))
        }
        return
      }
      for (const listener of listeners) listener(data)
    }
    if (preview) {
      queueMicrotask(() => {
        workspace = {
          kind: 'workspace',
          session: 'preview',
          drafts: [],
          preferences: { theme: 'system', sidebar: 'open' },
          items: [
            {
              id: 'preview',
              title: 'New chat',
              updated: Date.now(),
              workspace: '/Preview/Project',
            },
          ],
        }
        emit(workspace)
        for (const fn of listeners)
          fn({
            kind: 'snapshot',
            session: 'preview',
            history: [],
            draft: '',
            workspace: '/Preview/Project',
            model: 'Model',
            access: 'sandbox',
            effort: 'auto',
            preview: true,
          })
      })
    } else {
      parent.postMessage('kea:connect', '*', [channel.port2])
    }
  }
  function call(method, params = {}) {
    connect()
    if (
      legacyHost &&
      ['readFile', 'openFile', 'downloadFile', 'chooseFolder', 'models'].includes(method)
    )
      return Promise.reject(Error('Start Kea web again to use this feature.'))
    if (preview) {
      if (method === 'models') return Promise.resolve([{ id: 'Model' }])
      if (method === 'inspect') {
        emit({ kind: 'inspect', view: params.view })
        return Promise.resolve({ id: 'preview' })
      }
      if (method === 'context')
        return Promise.resolve({ items: [], messages: [], sources: [], mode: 'retained' })
      if (method === 'original') return Promise.resolve({ path: [], history: [] })
      if (method === 'list')
        return Promise.resolve({ initial: 'preview', items: workspace?.items || [] })
      return Promise.reject(Error('Open this page in Kea to use live sessions and project files.'))
    }
    return new Promise((resolve, reject) => {
      const token = id()
      const timer = ['chooseFolder', 'readFile', 'openFile', 'downloadFile'].includes(method)
        ? null
        : setTimeout(() => {
            calls.delete(token)
            reject(Error('No receipt. Check your chats before retrying. Use Kea 0.4 or newer.'))
          }, 30000)
      calls.set(token, { resolve, reject, timer })
      post({ kind: 'sessions', method, token, params })
    })
  }
  const sessions = Object.freeze({
    operationId: id,
    list: () => call('list'),
    read: (session) => call('current', { session }),
    history: (session) => call('original', { session }),
    context: (session) => call('context', { session }),
    checkpoint: ({ at, session }) => call('checkpoint', { at, session }),
    resume: (from, operation = id()) => call('resume', { from, operation }),
    setContext: ({ version, items, operation = id() }) =>
      call('setContext', { version, items, operation }),
    create: ({ parent = null, operation = id() } = {}) => call('new', { parent, operation }),
    open: (session) => call('open', { session }),
    rename: (session, title) => call('rename', { session, title }),
    archive: (session) => call('archive', { session }),
    restore: (session) => call('restore', { session }),
    fork: ({ at, session, operation = id() }) => call('fork', { session, at, operation }),
    edit: ({ at, head, text, operation = id() }) => call('edit', { at, head, text, operation }),
    inspect: (view = 'working') => call('inspect', { view }),
    draftEdit: (value) => post({ kind: 'editDraft', value }),
  })
  const files = Object.freeze({
    read: (path) => call('readFile', { path }),
    open: (path) => call('openFile', { path }),
    download: (path) => call('downloadFile', { path }),
    reveal: (path) => call('revealFile', { path }),
  })
  const settings = Object.freeze({
    open: () => call('openSettings'),
    setWork: (value) => call('setWork', { value }),
    models: () => call('models'),
    selectModel: (value) => call('setModel', { value }),
    setEffort: (value) => call('setEffort', { value }),
    setAccess: (value) => call('setAccess', { value }),
  })
  const projects = Object.freeze({
    choose: ({ carry = false } = {}) => call('chooseFolder', { carry }),
  })
  const ui = Object.freeze({
    openExternal: (url) => call('openExternal', { url }),
    refresh: () => call('refresh'),
    subscribe(fn) {
      workspaceListeners.add(fn)
      connect()
      if (workspace) fn(workspace)
      return () => workspaceListeners.delete(fn)
    },
    preference(key, value) {
      if (preview && workspace) {
        workspace.preferences[key] = value
        emit(workspace)
      } else post({ kind: 'preference', key, value })
    },
    addHeaderButton({ id, label, title = label, onClick }) {
      const slot = document.getElementById('headerActions')
      if (!slot) throw Error('Add a headerActions element in index.html first.')
      const button = document.createElement('button')
      if (id) button.id = id
      button.type = 'button'
      button.textContent = label
      button.title = title
      if (onClick) button.addEventListener('click', onClick)
      slot.append(button)
      return button
    },
  })
  return Object.freeze({
    sessions,
    files,
    projects,
    settings,
    ui,
    preview,
    subscribe(fn) {
      listeners.add(fn)
      connect()
      return () => listeners.delete(fn)
    },
    // Kept for older personal composers. The toolbar now participates in normal layout.
    toolbar(slot) {
      if (slot && !document.getElementById('topbar')) post({ kind: 'toolbar' })
    },
    search() {
      emit({ kind: 'search' })
    },
    draft(text) {
      post({ kind: 'draft', text })
    },
    queue(items) {
      post({ kind: 'queue', items })
    },
    send(text, { operation = id() } = {}) {
      const key = operation
      post({ kind: 'send', text, id: key })
      return key
    },
    steer(target, text, { operation = id() } = {}) {
      post({ kind: 'steer', target, text, id: operation })
      return operation
    },
    retry: (id, ticket) => call('retry', { id, ticket }),
    stop(id) {
      post({ kind: 'stop', id })
    },
  })
})()
