'use strict'
// Usage fields are optional, especially when replaying older conversations.
const meter = document.getElementById('meter')
const limitInput = document.getElementById('limit')
let reportedLimit,
  used,
  approximate,
  speed,
  retainedUsage = false,
  sample = 0
const shortCount = new Intl.NumberFormat('en-US', { notation: 'compact', maximumFractionDigits: 1 })
const compactCount = (n) => shortCount.format(n).replace('K', 'k')
const estimate = (text) => new TextEncoder().encode(text || '').length / 4

function showContext() {
  const limit = reportedLimit || Number(limitInput.value) || 1000000
  const count = Math.ceil(used ?? 0)
  const percent = (count / limit) * 100
  const label =
    (approximate || !reportedLimit ? '≈' : '') + compactCount(count) + '/' + compactCount(limit)
  const ratio = percent > 0 && percent < 1 ? '<1%' : Math.round(percent) + '%'
  document.getElementById('meter-count').textContent = label
  document.getElementById('meter-percent').textContent = ratio
  document
    .getElementById('meter-arc')
    .setAttribute('stroke-dashoffset', 100 - Math.min(100, Math.max(0, percent)))
  meter.setAttribute(
    'aria-label',
    'Context usage ' + label + ', ' + ratio + '. Open context settings',
  )
  meter.title =
    (approximate
      ? retainedUsage
        ? 'Estimated from retained messages and notes'
        : 'Estimated from conversation text'
      : 'Last reported model usage') +
    ': ' +
    count.toLocaleString() +
    ' tokens. ' +
    (reportedLimit ? 'Reported' : 'Assumed') +
    ' window: ' +
    limit.toLocaleString() +
    '. Click for details.'
  meter.classList.toggle('high', count >= limit * 0.9)
  limitInput.disabled = !!reportedLimit
  if (reportedLimit) limitInput.value = reportedLimit
  document.getElementById('usageCount').textContent =
    (approximate ? '≈' : '') + count.toLocaleString()
  document.getElementById('usageTotal').textContent = 'of ' + limit.toLocaleString() + ' tokens'
  document.getElementById('usageRatio').textContent = ratio
  document.getElementById('usageBar').value = Math.min(100, Math.max(0, percent))
  document.getElementById('windowOverride').hidden = !!reportedLimit
  document.getElementById('meter-info').textContent =
    (approximate ? 'Estimated at four bytes per token. ' : 'Based on the last reported usage. ') +
    (reportedLimit
      ? 'The model provider supplied the window size.'
      : 'The provider did not report a window size. Adjust the estimate below.')
}
let metricModel
function readLimit(e) {
  const id = (e.channelId || '') + '|' + e.model
  if (e.model && metricModel !== id) {
    metricModel = id
    if (reportedLimit) limitInput.value = limitInput.defaultValue
    reportedLimit = null
  }
  const n = e.contextWindow ?? e.context_window ?? e.contextWindowTokens
  if (Number.isSafeInteger(n) && n > 0) reportedLimit = n
}
// Keep measured speeds across reconnects within this tab.
const measuredRates = new Map()
let metricSession
function resetMetrics(e) {
  if (metricSession !== e.session) measuredRates.clear()
  metricSession = e.session
  used = 0
  approximate = true
  retainedUsage = false
  readLimit(e)
  showContext()
}
function startMetrics(node, { request, id }, running) {
  retainedUsage = false
  const cached = measuredRates.get(id)
  node.textContent = cached?.text || (running ? '… tokens/s' : '— tokens/s')
  node.title = cached?.title || (running ? 'Waiting for output' : 'No timing data for this reply')
  used += estimate(request)
  approximate = true
  speed = { node, id, running, chars: 0, output: 0, start: performance.now() }
}
function measure(e, replay) {
  // Older turns can belong to other models. Keep the live model's window.
  if (!replay) readLimit(e)
  if (e.kind === 'text' || e.kind === 'summary') {
    const delta = estimate(e.text)
    if (!replay || !speed.running) speed.chars += delta
    used += delta
    approximate = true
  } else if (e.kind === 'result' || e.kind === 'tool') {
    used += estimate(e.kind === 'result' ? JSON.stringify(e.output) : e.script || e.action)
    approximate = true
  }
  const u = e.usage || e
  const prompt = u.input_tokens ?? u.inputTokens ?? u.prompt_tokens ?? u.input
  const out = u.output_tokens ?? u.outputTokens ?? u.completion_tokens ?? u.output
  if (e.kind === 'usage' && (!replay || !speed.running) && Number.isFinite(out)) speed.output += out
  const count =
    e.contextTokens ??
    e.context_tokens ??
    ((e.kind === 'usage' || e.kind === 'completed') && Number.isFinite(prompt)
      ? prompt + (Number.isFinite(out) ? out : 0)
      : null)
  if (Number.isFinite(count)) {
    used = count
    approximate = !Number.isFinite(out) && count !== e.contextTokens && count !== e.context_tokens
  }
  const done = e.kind === 'completed' || e.kind === 'error'
  if (done && speed.node.textContent.startsWith('…')) {
    speed.node.textContent = '— tokens/s'
    speed.node.title = 'Not enough timing or output data'
  }
  const ms =
    e.elapsedMs ?? e.durationMs ?? e.elapsed_ms ?? e.duration_ms ?? u.elapsedMs ?? u.elapsed_ms
  const seconds = Number.isFinite(ms)
    ? ms / 1000
    : replay
      ? 0
      : (performance.now() - speed.start) / 1000
  const tokens = (done && Number.isFinite(out) && out) || (done && speed.output)
  const rate = e.tokensPerSecond ?? e.tokens_per_second ?? u.tokensPerSecond ?? u.tokens_per_second
  if (Number.isFinite(rate)) speed.reported = true
  if (
    Number.isFinite(rate) ||
    (!speed.reported && seconds > 0 && (done || seconds >= 0.5) && (tokens || speed.chars))
  ) {
    const exact = Number.isFinite(rate)
    speed.node.textContent =
      (exact || tokens ? '' : '≈') +
      (exact ? rate : (tokens || speed.chars) / seconds).toFixed(1) +
      ' tokens/s'
    speed.node.title = exact
      ? 'Reported speed'
      : (tokens ? 'Output tokens' : 'Estimated streamed text tokens') +
        ' per second, including waiting and tool time'
    if (speed.id != null)
      measuredRates.set(speed.id, { text: speed.node.textContent, title: speed.node.title })
  }
  if (!replay) showContext()
}
const usageDialog = document.getElementById('meter-dialog')
meter.onclick = () => usageDialog.showModal()
document.getElementById('meterClose').onclick = () => usageDialog.close()
usageDialog.onclose = () => {
  if (!limitInput.checkValidity()) limitInput.value = limitInput.defaultValue
  showContext()
}
limitInput.onchange = () => {
  if (limitInput.checkValidity()) showContext()
}

async function refreshRetainedUsage() {
  const ticket = ++sample
  if (!kea.sessions || parent === window) return
  try {
    const context = await kea.sessions.context()
    if (sample !== ticket || active || context.active || context.mode !== 'retained') return
    used = context.messages.reduce((n, m) => n + estimate(m.content), 0)
    approximate = retainedUsage = true
    showContext()
  } catch {
    // The regular meter remains usable while reconnecting.
  }
}
document.getElementById('meter-context').onclick = () => {
  usageDialog.close()
  kea.sessions.inspect('working').catch((e) => {
    document.getElementById('voice-status').textContent = e.message
  })
}
