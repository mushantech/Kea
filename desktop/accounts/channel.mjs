import { spawn } from 'node:child_process'
import { join } from 'node:path'

export class ChannelError extends Error {}
export function requireValue(condition, message) {
  if (!condition) throw new ChannelError(message)
}

const endpoints = {
  chat: '/chat/completions',
  responses: '/responses',
  messages: '/messages',
  'messages-bearer': '/messages',
  'claude-platform': '/messages',
}
export function apiBase(base, provider) {
  const message =
    'Use an HTTPS API base or HTTP on localhost, without a query, password or fragment.'
  requireValue(Object.hasOwn(endpoints, provider), 'Select a supported API protocol.')
  requireValue(
    typeof base === 'string' && base.length <= 2048 && !/[\s\\?#\x00-\x1f]/.test(base),
    message,
  )
  const url = URL.parse(base)
  const local = url && /^(localhost|\[::1\]|127(?:\.\d+){3})$/.test(url.hostname)
  requireValue(
    url &&
      (url.protocol === 'https:' || (local && url.protocol === 'http:')) &&
      !url.username &&
      !url.password &&
      url.hostname,
    message,
  )
  if (provider === 'claude-platform')
    requireValue(url.href === 'https://api.anthropic.com/v1', message)
  const path = url.pathname.replace(/\/+$/, '')
  for (const suffix of Object.values(endpoints))
    if (path.endsWith(suffix))
      requireValue(endpoints[provider] === suffix, 'Select the protocol matching this endpoint.')
  return url.origin + path
}
export function validModel(id) {
  return typeof id === 'string' && /^[!-~]{1,256}$/.test(id)
}
export function limit(n) {
  return Number.isInteger(n) && n > 0 && n <= 4294967295 ? n : null
}
export function validate(channel) {
  const { provider, label, secret, baseUrl } = channel
  const base = apiBase(baseUrl, provider)
  requireValue(
    typeof secret === 'string' && /^[!-~]{0,8192}$/.test(secret),
    'Check the API key for spaces or line breaks.',
  )
  requireValue(
    secret || /^(localhost|\[::1\]|127(?:\.\d+){3})$/.test(new URL(base).hostname),
    'Enter an API key for this remote channel.',
  )
  requireValue(
    typeof label === 'string' &&
      label.trim() &&
      label.length <= 96 &&
      !/[\x00-\x1f\x7f-\x9f\u202a-\u202e\u2066-\u2069]/.test(label),
    'Enter a short channel name.',
  )
  requireValue(
    !secret || ![label, base, channel.model].some((field) => field?.includes(secret)),
    'Keep the key only in the API key field.',
  )
  if (channel.model) requireValue(validModel(channel.model), 'Check the model ID.')
  return { ...channel, label: label.trim(), baseUrl: base }
}
export const isMessages = (provider) =>
  provider === 'claude-platform' || provider.startsWith('messages')
// A limit belongs to exactly one channel and model. Preserve edits even
// if a model temporarily disappears from discovery. IDs are never object keys.
export function withLimits(channel, item) {
  if (!item) return
  const manual = channel.overrides?.find((entry) => entry.id === item.id)
  const model = { ...item }
  if (!limit(model.max_output) && limit(manual?.maxOutput)) {
    model.max_output = manual.maxOutput
    model.max_output_source = 'manual'
  }
  if (!limit(model.context_window) && limit(manual?.contextWindow)) {
    model.context_window = manual.contextWindow
    model.context_window_source = 'manual'
  }
  return model
}
export function modelLimits(channel) {
  const info = withLimits(
    channel,
    channel.models.find((m) => m.id === channel.model),
  )
  return {
    maxOutput:
      isMessages(channel.provider) || info?.max_output_source === 'manual'
        ? limit(info?.max_output)
        : null,
    contextWindow: limit(info?.context_window),
  }
}
export function ready(channel) {
  return (
    !channel?.issue &&
    validModel(channel?.model) &&
    channel.models.some((m) => m.id === channel.model) &&
    (!isMessages(channel.provider) || Boolean(modelLimits(channel).maxOutput))
  )
}
export function assessment(reports) {
  const status = new Map()
  const measured = new Set()
  for (const report of reports) {
    const { model, effort, mode } = report
    const key = JSON.stringify([model, effort])
    if (!status.has(key)) status.set(key, { model, effort, passed: false, risk: false })
    const current = status.get(key)
    // Newest first. An inconclusive retest cannot become a fresh pass by
    // inheriting an older result. Keep earlier unresolved risk evidence.
    if (mode === 'reasoning' && !measured.has(key)) {
      measured.add(key)
      current.passed = report.status === 'pass'
    }
    if (
      (mode === 'reasoning' && report.status === 'review') ||
      (mode === 'fingerprint' && report.match === 'different')
    )
      current.risk = true
  }
  return [...status.values()]
}
export function payload(channel, protection) {
  validate(channel)
  requireValue(
    ready(channel),
    'Choose a model and complete the required limits before starting chat.',
  )
  const { provider, baseUrl, secret, model, label, id } = channel
  const { maxOutput } = modelLimits(channel)
  const models = channel.models.map((item) => withLimits(channel, item))
  return {
    channel: id,
    label,
    provider,
    baseUrl,
    secret,
    model,
    maxOutput,
    models,
    subscription: channel.source === 'chatgpt',
    reports: assessment(channel.reports),
    protection,
  }
}

// Model discovery and probes use the exact Rust transport that serves chat.
// No credential, channel name, prompt or answer is placed on the command line.
export function runProbe(resources, channel, sample, signal, lookup) {
  const { provider, baseUrl, secret, model } = validate(channel)
  const input = { provider, baseUrl, secret, lookup }
  if (sample)
    Object.assign(input, {
      model,
      maxOutput: modelLimits(channel).maxOutput,
      effort: sample.effort,
      prompt: sample.prompt,
    })
  const exe = join(resources, 'bin', process.platform === 'win32' ? 'kea.exe' : 'kea')
  signal?.throwIfAborted()
  return new Promise((resolve, reject) => {
    const child = spawn(exe, ['--json', 'probe'], {
      stdio: ['pipe', 'pipe', 'ignore'],
      windowsHide: true,
      cwd: resources,
      signal,
    })
    const timer = setTimeout(() => child.kill(), sample ? 310000 : 18000)
    const chunks = []
    let size = 0
    const fail = () =>
      reject(
        new ChannelError(
          sample
            ? 'The model request failed. Check credentials and effort.'
            : 'Could not list models. Check this channel or enter a model ID.',
        ),
      )
    child.on('error', fail)
    child.stdin.on('error', () => {})
    child.stdout.on('data', (data) => {
      size += data.length
      if (size > 8 * 1024 * 1024) child.kill()
      else chunks.push(data)
    })
    child.on('close', (code) => {
      clearTimeout(timer)
      if (code !== 0 || signal?.aborted) return fail()
      try {
        const result = JSON.parse(Buffer.concat(chunks).toString('utf8'))
        if (sample && typeof result.text === 'string') return resolve(result.text)
        if (!sample && result.models?.length && result.models.length <= 16384)
          return resolve(result.models)
      } catch {}
      fail()
    })
    child.stdin.end(JSON.stringify(input))
  })
}
