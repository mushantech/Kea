//! CC Switch is a read-only source. Never run config snippets, credential
//! helpers or proxy commands, or look up named environment variables.
import { createHash } from 'node:crypto'
import { existsSync, readFileSync, statSync } from 'node:fs'
import { isAbsolute, join } from 'node:path'
import { DatabaseSync } from 'node:sqlite'
import { parse } from 'smol-toml'
import { apiBase, validModel, validate } from './channel.mjs'

const openai = 'https://api.openai.com/v1'
const anthropic = 'https://api.anthropic.com/v1'
function readJson(path) {
  if (statSync(path).size > 16 * 1024 * 1024) throw Error('Oversized CC Switch file')
  return JSON.parse(readFileSync(path, 'utf8'))
}
function locate(home, appData) {
  const defaultPath = join(home, '.cc-switch')
  if (!appData || !isAbsolute(appData)) return defaultPath
  try {
    const config = readJson(join(appData, 'com.ccswitch.desktop', 'app_paths.json'))
    const override = config.app_config_dir_override?.replace(/^~[\\/]/, home + '/')
    if (override && isAbsolute(override) && existsSync(override)) return override
  } catch {}
  return defaultPath
}
function readRows(root) {
  const path = join(root, 'cc-switch.db')
  if (existsSync(path)) {
    const db = new DatabaseSync(path, {
      readOnly: true,
      allowExtension: false,
      enableDoubleQuotedStringLiterals: false,
      timeout: 600,
    })
    try {
      db.exec('PRAGMA trusted_schema=OFF; PRAGMA query_only=ON')
      return db
        .prepare(
          'SELECT id,app_type,name,settings_config FROM providers ORDER BY app_type,name LIMIT 1024',
        )
        .all()
    } finally {
      db.close()
    }
  }
  const legacy = join(root, 'config.json')
  if (!existsSync(legacy)) return null
  const data = readJson(legacy)
  const rows = []
  for (const [app, config] of Object.entries(data.apps || data))
    for (const [id, item] of Object.entries(config?.providers || {}))
      rows.push({
        app_type: app,
        id,
        name: item.name,
        settings_config: item.settingsConfig ?? item.settings_config,
      })
  return rows
}
function clean(value) {
  return typeof value === 'string' &&
    !/^(?:\$\{|\{env:|\{file:|\$[A-Z_]|PROXY_MANAGED|sk-xxx)/i.test(value)
    ? value.trim()
    : ''
}
function components(app, c) {
  const env = c.env || {}
  if (app === 'codex') {
    const t = typeof c.config === 'string' ? parse(c.config) : c.config || {}
    const entry = t.model_providers?.[t.model_provider] || {}
    const base = entry.base_url || t.openai_base_url || t.base_url
    const known = !t.model_provider || t.model_provider === 'openai'
    const url = base || (known ? openai : undefined)
    const token =
      clean(c.auth?.OPENAI_API_KEY) ||
      clean(entry.experimental_bearer_token) ||
      clean(t.experimental_bearer_token)
    return [entry.wire_api === 'chat' ? 'chat' : 'responses', url, token, t.model]
  }
  if (app === 'claude' || app === 'claude-desktop') {
    const key = clean(env.ANTHROPIC_API_KEY)
    const bearer = clean(env.ANTHROPIC_AUTH_TOKEN)
    return [
      bearer && !key ? 'messages-bearer' : 'messages',
      env.ANTHROPIC_BASE_URL || anthropic,
      key || bearer,
      env.ANTHROPIC_MODEL,
    ]
  }
  if (app === 'gemini' || app === 'agy')
    return [
      'chat',
      env.GOOGLE_GEMINI_BASE_URL || 'https://generativelanguage.googleapis.com/v1beta/openai',
      clean(env.GEMINI_API_KEY) || clean(env.GOOGLE_API_KEY),
      env.GEMINI_MODEL,
    ]
  if (app === 'grokbuild') {
    const data = typeof c.config === 'string' ? parse(c.config) : c.config || {}
    return ['chat', data.base_url || 'https://api.x.ai/v1', clean(data.api_key), data.model]
  }
  const settings = c.options || c.provider || c
  const protocol =
    c.npm === '@ai-sdk/anthropic' || c.api === 'anthropic-messages'
      ? 'messages'
      : c.npm === '@ai-sdk/openai' || c.api === 'openai-responses'
        ? 'responses'
        : 'chat'
  return [
    protocol,
    settings.baseURL || settings.baseUrl || settings.base_url || c.url,
    clean(settings.apiKey) || clean(settings.api_key) || clean(settings.bearerToken),
    c.model || Object.keys(c.models || {})[0],
  ]
}
function extract(row) {
  const app = String(row.app_type).slice(0, 48)
  const data =
    typeof row.settings_config === 'string' ? JSON.parse(row.settings_config) : row.settings_config
  const [provider, raw, secret, hint] = components(app, data)
  const baseUrl = apiBase(raw, provider)
  const model = validModel(hint) && (!secret || !hint.includes(secret)) ? hint : ''
  const label = String(row.name || app)
    .trim()
    .slice(0, 90)
  if (!label || /[\x00-\x1f\x7f-\x9f\u202a-\u202e\u2066-\u2069]/.test(label)) throw Error()
  if (secret && [baseUrl, label, app].some((s) => s.includes(secret))) throw Error()
  const id =
    'cc-' +
    createHash('sha256')
      .update(JSON.stringify([app, row.id, baseUrl, provider]))
      .digest('hex')
      .slice(0, 32)
  const item = { id, app, source: 'cc', label, provider, baseUrl, secret, model }
  try {
    validate(item)
    return { ...item, action: 'import' }
  } catch {
    const action = [openai, 'https://api.openai.com'].includes(baseUrl)
      ? 'chatgpt'
      : [anthropic, 'https://api.anthropic.com'].includes(baseUrl)
        ? 'claude'
        : 'key'
    return { ...item, secret: '', action }
  }
}

export function discoverCC({ home, appData }) {
  try {
    const rows = readRows(locate(home, appData))
    if (!rows) return { status: 'missing', items: [], skipped: 0 }
    const items = []
    for (const row of rows) {
      try {
        items.push(extract(row))
      } catch {}
    }
    return { status: 'found', items, skipped: rows.length - items.length }
  } catch {
    return { status: 'unavailable', items: [], skipped: 0 }
  }
}
export function summarizeCC(result) {
  return {
    status: result.status,
    skipped: result.skipped,
    items: result.items.map(({ id, app, label, provider, action, baseUrl, model }) => ({
      id,
      app,
      label,
      provider,
      action,
      model,
      origin: new URL(baseUrl).origin,
      ...(action === 'key' ? { baseUrl } : {}),
    })),
  }
}
