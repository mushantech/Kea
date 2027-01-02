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

// Use the server's estimate attached to each reply. Never multiply all
// historical tokens by the currently selected model's rate.
const priceFormat = new Intl.NumberFormat('en-US', {
  style: 'currency',
  currency: 'USD',
  minimumFractionDigits: 2,
  maximumFractionDigits: 6,
})
const priceText = (usd) => (usd > 0 && usd < 0.000001 ? '<$0.000001' : priceFormat.format(usd))
const priceOrigin = {
  provider: 'Channel',
  catalog: 'models.dev',
  bundled: 'Built-in reference',
  manual: 'Custom',
}
const estimates = new Map()
const estimatedTotal = document.getElementById('estimatedTotal')
let currentRates, windowSource, maxOutput, planRates
function reviewSummary(data) {
  if (!data || !(data.localChecks || data.permissionReviews || data.goalChecks)) return []
  const line = (count, label, tokens) =>
    count +
    ' ' +
    label +
    (count === 1 ? '' : 's') +
    (count && Number.isFinite(tokens) ? ' (' + tokens.toLocaleString() + ' tokens)' : '')
  return [
    ...(data.localChecks ? [line(data.localChecks, 'local check', 0)] : []),
    line(data.permissionReviews, 'permission review', data.permissionTokens),
    ...(data.goalChecks ? [line(data.goalChecks, 'goal check', data.goalTokens)] : []),
  ]
}
function receipt(node, id, data) {
  if (!id) return
  estimates.set(id, data)
  const checks = reviewSummary(data)
  if (Number.isFinite(data?.usd)) {
    const tag = document.createElement('small')
    tag.className = 'reply-cost'
    tag.textContent = '≈' + priceText(data.usd) + (data.equivalent ? ' API equivalent' : '')
    tag.title = [
      (priceOrigin[data.source] || 'Reference') + ' estimate',
      data.requests + ' completed calls',
      ...checks,
      ...(data.interrupted ? [data.interrupted + ' interrupted calls excluded'] : []),
      data.inputTokens.toLocaleString() + ' input',
      data.outputTokens.toLocaleString() + ' output',
      data.cacheReadTokens.toLocaleString() + ' cache reads',
      data.cacheWriteTokens.toLocaleString() + ' cache writes',
    ].join(' · ')
    node.append(tag)
  } else if (checks.length) {
    const indicator = document.createElement('small')
    const count = data.permissionReviews || data.localChecks || data.goalChecks
    const label = data.permissionReviews
      ? 'permission review'
      : data.localChecks
        ? 'local check'
        : 'goal check'
    indicator.textContent = count + ' ' + label + (count === 1 ? '' : 's')
    indicator.title = checks.join(' · ')
    node.append(indicator)
  }
}
function showCosts() {
  const all = [...estimates.values()]
  const priced = all.filter((x) => Number.isFinite(x?.usd))
  const total = priced.reduce((value, x) => value + x.usd, 0)
  estimatedTotal.textContent = priced.length ? '≈' + priceText(total) : '—'
  const info = []
  if (priced.length)
    info.push(
      priced.length === all.length
        ? 'All completed replies in this view.'
        : priced.length + ' of ' + all.length + ' completed replies have estimates.',
    )
  else if (all.length) info.push('No complete estimate for these replies.')
  else info.push('An estimate appears after a reply with reported usage.')
  if (priced.some((x) => x.equivalent) || planRates)
    info.push('Plan usage is shown at equivalent API rates.')
  if (all.some((x) => x?.interrupted))
    info.push('Interrupted streams are excluded. Your provider may still bill them.')
  if (all.some((x) => x?.reported < x?.requests)) info.push('Some calls did not report usage.')
  if (all.some((x) => x?.usd == null && x?.source && x.reported === x.requests))
    info.push('Some cache rates or usage details are missing.')
  const totals = {}
  for (const key of ['localChecks', 'permissionReviews', 'goalChecks'])
    totals[key] = all.reduce((sum, turn) => sum + (turn?.[key] || 0), 0)
  const checks = reviewSummary(totals)
  if (checks.length) info.push(checks.join(' · ') + '.')
  document.getElementById('estimateNote').textContent = info.join(' ')
  const rates = document.getElementById('activeRates')
  const facts = []
  if (maxOutput) facts.push(maxOutput.toLocaleString() + ' max output tokens')
  if (currentRates) {
    facts.push((priceOrigin[currentRates.source] || 'Reference') + ' per 1M tokens')
    facts.push(
      priceText(currentRates.input) + ' input · ' + priceText(currentRates.output) + ' output',
    )
    if (currentRates.cache_read != null)
      facts.push(priceText(currentRates.cache_read) + ' cache read')
    if (currentRates.cache_write != null)
      facts.push(priceText(currentRates.cache_write) + ' cache write')
    for (const tier of currentRates.tiers ?? [])
      facts.push(
        'Above ' +
          tier.above.toLocaleString() +
          ' input tokens · ' +
          priceText(tier.input) +
          ' in · ' +
          priceText(tier.output) +
          ' out',
      )
  } else facts.push('Price unknown for the selected model')
  rates.textContent = facts.join('  ·  ')
}

function showContext() {
  const limit = reportedLimit || (limitInput.checkValidity() && Number(limitInput.value)) || 0
  const count = Math.ceil(used ?? 0)
  const percent = limit ? (count / limit) * 100 : 0
  const label =
    (approximate || !reportedLimit ? '≈' : '') +
    compactCount(count) +
    (limit ? '/' + compactCount(limit) : ' tokens')
  const ratio = !limit ? '—' : percent > 0 && percent < 1 ? '<1%' : Math.round(percent) + '%'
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
    (limit
      ? (reportedLimit ? priceOrigin[windowSource] || 'Channel' : 'Custom') +
        ' window ' +
        limit.toLocaleString()
      : 'Window unknown') +
    '. Click for details.'
  meter.classList.toggle('high', Boolean(limit) && count >= limit * 0.9)
  limitInput.disabled = !!reportedLimit
  if (reportedLimit) limitInput.value = reportedLimit
  document.getElementById('usageCount').textContent =
    (approximate ? '≈' : '') + count.toLocaleString()
  document.getElementById('usageTotal').textContent = limit
    ? 'of ' + limit.toLocaleString() + ' tokens'
    : 'tokens · window unknown'
  document.getElementById('usageBar').hidden = !limit
  document.getElementById('usageRatio').textContent = ratio
  document.getElementById('usageBar').value = Math.min(100, Math.max(0, percent))
  document.getElementById('windowOverride').hidden = !!reportedLimit
  document.getElementById('meter-info').textContent =
    (approximate ? 'Estimated at four bytes per token. ' : 'Based on the last reported usage. ') +
    (reportedLimit
      ? 'Window from ' + (priceOrigin[windowSource] || 'your channel') + '.'
      : 'Enter a window below if you know it.')
  if (document.getElementById('meter-dialog').open) showCosts()
}
let metricModel
const localWindows = new Map()
function readLimit(e) {
  if (!['settings', 'snapshot'].includes(e.kind)) return
  const id = JSON.stringify([e.channelId || '', e.model])
  if (metricModel && !reportedLimit && limitInput.checkValidity())
    localWindows.set(metricModel, limitInput.value)
  metricModel = id
  const n = e.contextWindow ?? e.context_window ?? e.contextWindowTokens
  reportedLimit = Number.isSafeInteger(n) && n > 0 ? n : null
  limitInput.value = reportedLimit ?? localWindows.get(id) ?? ''
  windowSource = e.contextWindowSource
  maxOutput = e.maxOutput
  currentRates = e.pricing
  planRates = e.subscription
}
// Keep measured speeds across reconnects within this tab.
const measuredRates = new Map()
let metricSession
function resetMetrics(e) {
  if (metricSession !== e.session) measuredRates.clear()
  metricSession = e.session
  estimates.clear()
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
  if (!replay && !done) showContext()
}
const usageDialog = document.getElementById('meter-dialog')
meter.onclick = () => {
  showCosts()
  usageDialog.showModal()
}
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
