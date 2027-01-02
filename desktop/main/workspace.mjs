import { createHash } from 'node:crypto'
import { readFile } from 'node:fs/promises'
import { join, resolve } from 'node:path'
import { canEncrypt, replaceEncrypted } from './private-file.mjs'

const chat = /^[a-zA-Z0-9_-]{1,80}$/
const operation = /^[a-f0-9]{32}$/
const matches = (value, pattern) => typeof value === 'string' && pattern.test(value)
function clean(key, value) {
  if (key === 'last' && matches(value, chat)) return value
  if (key === 'theme' && ['light', 'system', 'dark'].includes(value)) return value
  if (key === 'sidebar' && ['open', 'closed'].includes(value)) return value
  if (typeof key !== 'string' || !/^(composer|revision|queue):[a-zA-Z0-9_-]{1,80}$/.test(key))
    return
  if (value === null) return null
  if (key.startsWith('queue:')) {
    if (
      !Array.isArray(value) ||
      value.some((v) => !matches(v?.id, operation) || typeof v?.text !== 'string')
    )
      return
    if (!value.length) return null
    return value.map((v) => ({ id: v.id, text: v.text, pauseAfter: v.pauseAfter === true }))
  }
  if (typeof value?.text !== 'string') return
  if (key.startsWith('revision:')) {
    const { at, head, text, operation: id } = value
    if (typeof at === 'string' && typeof head === 'string' && matches(id, operation))
      return { at, head, text, operation: id }
    return
  }
  if (!value.text) return null
  return { text: value.text, ...(matches(value.id, operation) ? { id: value.id } : {}) }
}

// Session storage is scoped to a port, which changes whenever the service
// restarts. Mirror only drafts and presentation settings across those ports.
// Tools, access grants and pending execution are never serializable here.
export async function openWorkspace(dir, storage, warning, profile = process.env.KEA_HOME) {
  const suffix = profile
    ? '-' + createHash('sha256').update(resolve(profile)).digest('hex').slice(0, 24)
    : ''
  const file = join(dir, 'workspace' + suffix + '.v1')
  const values = new Map()
  let locked = false,
    dirty = false,
    timer,
    warningText = '',
    tail = Promise.resolve()
  try {
    const bytes = await readFile(file)
    if (!(await canEncrypt(storage))) throw Error()
    const { result } = await storage.decryptStringAsync(bytes)
    const state = JSON.parse(result)
    if (state?.version !== 1 || !state.values || typeof state.values !== 'object') throw Error()
    for (const [k, v] of Object.entries(state.values)) {
      const entry = clean(k, v)
      if (entry != null) values.set(k, entry)
    }
  } catch (error) {
    if (error.code !== 'ENOENT') {
      locked = true
      warningText =
        'Drafts are in memory only. Unlock the original system account and reopen Kea. Your saved drafts were preserved.'
    }
  }
  function flush() {
    clearTimeout(timer)
    timer = undefined
    if (!dirty || locked) return tail
    const state = { version: 1, values: Object.fromEntries(values) }
    dirty = false
    tail = tail
      .then(async () => {
        if (!(await canEncrypt(storage))) throw Error()
        await replaceEncrypted(file, storage, state)
        warningText = ''
      })
      .catch(() => {
        dirty = true
        if (!warningText) {
          warningText =
            'Drafts are in memory only. Check disk space and unlock your system keychain before quitting.'
          warning(warningText)
        }
      })
    return tail
  }
  return {
    read: () => ({ values: Object.fromEntries(values), warning: warningText }),
    update(key, value) {
      const entry = clean(key, value)
      if (entry === undefined) return
      if (entry === null) {
        if (!values.delete(key)) return
      } else {
        if (values.get(key) === entry) return
        values.set(key, entry)
      }
      if (locked) return
      dirty = true
      timer ??= setTimeout(flush, 350)
    },
    flush,
  }
}
