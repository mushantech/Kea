'use strict'
const $ = (id) => document.getElementById(id)
const host = window.keaDesktop
const all = (selector) => document.querySelectorAll(selector)
const make = (tag, text, className) => {
  const el = document.createElement(tag)
  if (text != null) el.textContent = text
  if (className) el.className = className
  return el
}
function icon(id) {
  const svg = document.createElementNS('http://www.w3.org/2000/svg', 'svg')
  const use = document.createElementNS(svg.namespaceURI, 'use')
  use.setAttribute('href', '#' + id)
  svg.setAttribute('aria-hidden', 'true')
  svg.append(use)
  return svg
}
function button(label, action, css) {
  const el = make('button', label, css)
  el.type = 'button'
  el.onclick = action
  return el
}
function text(target, message = '') {
  target.hidden = !message
  target.textContent = message
}
function description(title, sub) {
  const el = make('span', null, 'description')
  el.append(make('strong', title), make('small', sub))
  el.title = title + ' · ' + sub
  return el
}

let state, busy, editing, apiId
const marked = new Set()
const saved = (id) => state.channels.find((c) => c.id === id)
const errors = (message) => {
  const dialog = [...all('dialog[open]')].filter((d) => d.id !== 'activity').at(-1)
  const target = dialog?.querySelector('.error') || $('alert')
  text(target, message)
  if (message) target.scrollIntoView({ block: 'nearest' })
}
const activity = {
  import: ['Import channels', 'Checking models on the selected channels.'],
  api: ['Connect API', 'Requesting the model list.'],
  oauth: [
    'Continue in your browser',
    'Complete sign-in, then return to Kea. The window will update automatically.',
  ],
  refresh: ['Refresh models', 'Checking the saved endpoint.'],
  check: ['Model check', 'Preparing isolated requests.'],
  remove: ['Remove channel', 'Removing the local connection.'],
}
async function act(method, params = {}, done) {
  if (busy) return
  busy = method
  errors('')
  const label = activity[method]
  if (label) {
    $('activity-title').textContent = label[0]
    $('operation').textContent = label[1]
    $('progress').removeAttribute('value')
    $('cancel-task').hidden = method === 'remove'
    $('cancel-task').disabled = false
    $('activity').showModal()
  }
  try {
    const next = await host.invoke(method, params)
    $('activity').close()
    if (next) state = next
    render()
    done?.()
  } catch (error) {
    $('activity').close()
    if (method === 'oauth' || method === 'refresh' || method === 'start') await sync()
    errors(
      error.message
        .replace(/^.*?(?:ChannelError|Error): /g, '')
        .replace(/^.*?(?:ChannelError|Error): /, ''),
    )
  } finally {
    busy = null
    $('start-chat').disabled = !saved(state?.active)?.ready
  }
}
function abort() {
  if (busy === 'remove') return
  $('cancel-task').disabled = true
  void host.invoke('cancel')
}
$('cancel-task').onclick = abort
$('activity').oncancel = (event) => {
  event.preventDefault()
  abort()
}
for (const b of all('[data-close]')) b.onclick = () => b.closest('dialog').close()
function tab(name) {
  for (const b of all('[data-tab]')) {
    const active = b.dataset.tab === name
    $(b.dataset.tab).hidden = !active
    if (active) b.setAttribute('aria-current', 'page')
    else b.removeAttribute('aria-current')
  }
  document.querySelector('main').scrollTop = 0
  if (name === 'computer') void checkAccess()
}
for (const b of all('[data-tab]')) b.onclick = () => tab(b.dataset.tab)
$('add-from-check').onclick = () => tab('connections')
$('go-checks').onclick = () => tab('checks')
$('start-chat').onclick = () => act('start', { id: state.active })
$('scan').onclick = () => act('scan')
let checkingAccess = false
async function checkAccess() {
  if (checkingAccess || $('computer').hidden) return
  checkingAccess = true
  $('cu-refresh').disabled = true
  try {
    const info = await host.computer('status')
    $('cu-mac').hidden = !info.mac
    $('cu-platform').textContent = info.mac ? 'macOS permissions' : 'Desktop apps'
    text(
      $('cu-state'),
      info.mac
        ? ''
        : 'Kea uses the current Windows desktop. Keep the session unlocked. Elevated windows may not accept input.',
    )
    if (info.mac) {
      const input = info.input && info.accessibility
      for (const [id, ready] of [
        ['input', input],
        ['screen', info.screen],
      ]) {
        const tag = $(id + '-status')
        tag.textContent = ready ? 'Allowed' : 'Permission needed'
        tag.classList.toggle('active', ready)
      }
      $('cu-hint').hidden = input && info.screen
    }
  } catch {
    $('cu-mac').hidden = true
    text($('cu-state'), 'Unable to read permissions. Reopen Kea and choose Recheck.')
  } finally {
    checkingAccess = false
    $('cu-refresh').disabled = false
  }
}
$('cu-refresh').onclick = checkAccess
window.addEventListener('focus', checkAccess)
for (const kind of ['input', 'screen']) {
  $('cu-' + kind).onclick = async () => {
    try {
      await host.computer(kind)
      await checkAccess()
    } catch {
      text($('cu-state'), 'Open System Settings → Privacy & Security, enable Kea and return here.')
    }
  }
}
$('computer-test').onclick = async () => {
  const button = $('computer-test')
  const report = $('computer-result')
  button.disabled = true
  delete report.dataset.pass
  text(report, 'Checking the sample form…')
  try {
    const result = await host.computer('test')
    if (result.failedAt) {
      report.dataset.pass = 'false'
      text(report, 'Stopped while ' + result.failedAt + '. Reopen Kea and try again.')
      return
    }
    if (!Number.isFinite(result.startup) || !Number.isFinite(result.elapsed)) throw Error()
    report.dataset.pass = 'true'
    text(
      report,
      'Passed · Window opened in ' +
        result.startup +
        ' ms · Three actions and a screenshot in ' +
        result.elapsed +
        ' ms',
    )
  } catch {
    report.dataset.pass = 'false'
    text(report, 'The check did not finish. Reopen Kea and run the check again.')
  } finally {
    button.disabled = false
  }
}

function selection() {
  $('import-bar').hidden = !state.cc.items.some((c) => c.action === 'import' && !saved(c.id))
  $('selection').textContent = marked.size
    ? marked.size + ' selected'
    : 'Only selected channels are copied.'
  $('import').disabled = marked.size === 0
}
function renderCC() {
  const { items, status, skipped } = state.cc
  const list = $('cc-list')
  list.replaceChildren()
  text($('cc-count'), status === 'found' ? String(items.length) + ' found' : '')
  text(
    $('cc-info'),
    status === 'missing'
      ? 'No local installation found. Connect an account or add an API below.'
      : status === 'unavailable'
        ? 'Could not read the CC Switch database. Close CC Switch and rescan, or add a channel below.'
        : skipped
          ? skipped + ' additional entries could not be imported. Add them as a custom API.'
          : '',
  )
  for (const id of marked) if (!items.some((c) => c.id === id) || saved(id)) marked.delete(id)
  for (const item of items) {
    const imported = saved(item.id)
    const selectable = item.action === 'import' && !imported
    const row = make(selectable ? 'label' : 'div', null, selectable ? '' : 'entry')
    if (selectable) {
      const field = make('input')
      field.type = 'checkbox'
      field.value = item.id
      field.checked = marked.has(item.id)
      field.onchange = () => {
        if (field.checked) marked.add(item.id)
        else marked.delete(item.id)
        selection()
      }
      row.append(field)
    } else {
      const glyph = icon(imported ? 'channels' : 'key')
      glyph.classList.add('icon')
      row.append(glyph)
    }
    row.append(description(item.label, item.origin), make('span', item.app, 'tag'))
    if (imported) row.append(button('Imported', () => configure(imported.id), 'quiet'))
    else if (!selectable)
      row.append(
        item.action === 'key'
          ? button('Add key', () => showApi(item), 'quiet')
          : button('Sign in', () => oauth(item.action), 'quiet'),
      )
    list.append(row)
  }
  selection()
}
$('import').onclick = () =>
  act('import', { ids: [...marked] }, () => {
    const need = state.channels.find((c) => !c.ready && !c.issue)
    if (need) configure(need.id)
  })
function renderChannels() {
  $('heading').textContent = state.channels.length ? 'Model channels' : 'Connect your models'
  $('subheading').textContent = state.channels.length
    ? 'Switch providers here. Choose a model and reasoning effort in chat.'
    : 'Choose the providers Kea can use on this device.'
  $('saved').hidden = !state.channels.length
  $('saved-count').textContent = state.channels.length + ' saved'
  const list = $('channel-list')
  list.replaceChildren()
  for (const c of state.channels) {
    const row = make('div', null, 'entry')
    const edit = button('', () => configure(c.id), 'icon quiet')
    edit.title = 'Settings for ' + c.label
    edit.setAttribute('aria-label', edit.title)
    edit.append(icon('settings'))
    const account =
      c.source === 'chatgpt' ? 'ChatGPT plan · ' : c.source === 'claude' ? 'Claude Platform · ' : ''
    if (c.issue) {
      const consent = c.issue === 'consent'
      const status = consent
        ? 'Enable token sharing'
        : c.issue === 'signedOut'
          ? 'Signed out'
          : 'Reconnect required'
      row.append(description(c.label, account + status))
      row.append(button(consent ? 'Reconnect' : 'Sign in', () => oauth(c.source, c.id)))
      const forget = button('Forget', () => confirmRemove(c.id), 'quiet')
      row.append(forget)
      list.append(row)
      continue
    }
    row.append(description(c.label, account + (c.model || 'Model needed')))
    if (c.id === state.active && c.ready) row.append(make('span', 'Active', 'tag active'))
    else if (c.ready) row.append(button('Use', () => act('activate', { id: c.id })))
    else row.append(button('Finish setup', () => configure(c.id)))
    row.append(edit)
    list.append(row)
  }
  const current = saved(state.active)
  $('current-name').textContent = current?.label || 'No channel selected'
  $('current-model').textContent =
    current?.model ||
    (state.channels.length ? 'Finish setup to start.' : 'Connect at least one channel to start.')
  $('start-chat').disabled = !current?.ready
  $('start-chat').querySelector('span').textContent = state.started
    ? 'Back to chat'
    : 'Start chatting'
}
function afterAdd(previous, id) {
  const added = id ? saved(id) : state.channels.find((c) => !previous.includes(c.id))
  if (added && !added.ready && !added.issue) configure(added.id)
  else if (added) $('saved').scrollIntoView({ block: 'nearest' })
}
function oauth(source, id) {
  const previous = state.channels.map((c) => c.id)
  return act('oauth', { source, id }, () => {
    $('configure').close()
    afterAdd(previous, id)
  })
}
$('chatgpt-usage').onclick = () => act('chatgptUsage')
$('chatgpt').onclick = () => oauth('chatgpt')
$('claude').onclick = () => oauth('claude')
$('add-api').onclick = () => showApi()
function showApi(item) {
  apiId = item?.source === 'api' ? item.id : undefined
  $('api-title').textContent = apiId ? 'Edit API' : 'Custom API'
  $('api-label').value = item?.label || ''
  $('api-base').value = item?.baseUrl || ''
  $('api-protocol').value = item?.provider || 'chat'
  $('api-key').value = ''
  $('api-key').placeholder =
    apiId && item.hasKey
      ? 'Leave blank to keep this key for the same endpoint'
      : 'Optional on localhost'
  text($('api').querySelector('.error'))
  $('api').showModal()
}
$('api').onclose = () => {
  $('api-key').value = ''
}
$('api-form').onsubmit = (e) => {
  e.preventDefault()
  const previous = state.channels.map((c) => c.id)
  act(
    'api',
    {
      id: apiId,
      label: $('api-label').value.trim(),
      baseUrl: $('api-base').value.trim(),
      provider: $('api-protocol').value,
      secret: $('api-key').value.trim(),
    },
    () => {
      $('api-key').value = ''
      $('api').close()
      $('configure').close()
      afterAdd(previous, apiId)
    },
  )
}
let lookupTimer
let lookupGeneration = 0
let displayedModel = ''
const modelDrafts = new Map()
const whole = new Intl.NumberFormat('en-US')
const dollars = new Intl.NumberFormat('en-US', {
  style: 'currency',
  currency: 'USD',
  minimumFractionDigits: 0,
  maximumFractionDigits: 8,
})
const sources = {
  provider: 'Channel',
  catalog: 'models.dev',
  bundled: 'Built-in reference',
  manual: 'Custom',
}
function captureLimits() {
  if (displayedModel) {
    modelDrafts.set(displayedModel, {
      max_output: $('max-output').value,
      context_window: $('context-window').value,
    })
  }
}
function rateText(rates) {
  const parts = ['Input ' + dollars.format(rates.input), 'Output ' + dollars.format(rates.output)]
  if (rates.cache_read != null) parts.push('Cache read ' + dollars.format(rates.cache_read))
  if (rates.cache_write != null) parts.push('Cache write ' + dollars.format(rates.cache_write))
  return parts.join('  ·  ')
}
function modelSummary(c, m) {
  const box = $('model-facts')
  box.replaceChildren()
  const facts = make('div', null, 'limits')
  for (const [field, title] of [
    ['context_window', 'Context window'],
    ['max_output', 'Max output tokens'],
  ]) {
    if (!m?.[field] || m[field + '_source'] === 'manual') continue
    const fact = make('div')
    const origin = sources[m[field + '_source']] ?? sources.provider
    fact.append(make('span', title), make('strong', whole.format(m[field])), make('small', origin))
    facts.append(fact)
  }
  if (facts.children.length) box.append(facts)
  const pricing = m?.pricing
  const rates = make('div', null, 'rates')
  if (pricing) {
    const basis = c.source === 'chatgpt' ? 'API equivalent' : 'Estimated API cost'
    rates.append(make('span', basis + ' per 1M tokens · ' + (sources[pricing.source] ?? 'Channel')))
    rates.append(make('div', rateText(pricing)))
    if (pricing.tiers?.length) {
      const more = make('details')
      more.append(make('summary', 'Long-context rates'))
      for (const tier of pricing.tiers) {
        more.append(
          make('span', 'Above ' + whole.format(tier.above) + ' input tokens'),
          make('div', rateText(tier)),
        )
      }
      rates.append(more)
    }
    if (c.source === 'chatgpt') rates.append(make('small', 'Actual usage depends on your plan.'))
  } else {
    rates.append(
      make('span', 'Price unknown'),
      make('div', 'This model can be used without a cost estimate.'),
    )
  }
  box.append(rates)
}
function renderLimits(c, m) {
  displayedModel = m?.id ?? ''
  const draft = modelDrafts.get(displayedModel)
  const messages = c.provider.startsWith('messages') || c.provider === 'claude-platform'
  for (const [field, id] of [
    ['max_output', 'max-output'],
    ['context_window', 'context-window'],
  ]) {
    const input = $(id)
    const automatic = Boolean(m?.[field] && m[field + '_source'] !== 'manual')
    input.parentElement.hidden = input.disabled = automatic || !displayedModel
    input.required = !input.disabled && messages && field === 'max_output'
    input.value = input.disabled ? '' : (draft?.[field] ?? m?.[field] ?? '')
    input.placeholder = input.required ? 'Required' : 'Optional'
  }
  const missing = !$('max-output').disabled || !$('context-window').disabled
  $('manual-limits').hidden = !missing
  $('model-facts').hidden = !displayedModel
  if (displayedModel) modelSummary(c, m)
  text(
    $('limit-note'),
    !missing
      ? ''
      : $('max-output').required
        ? 'Messages needs an output limit. Enter the maximum from your provider.'
        : 'Only missing limits are editable. Leave them blank to use the provider defaults.',
  )
  $('save-channel').disabled = false
}
function limits() {
  const c = saved(editing)
  const id = $('manual').hidden ? $('model').value : $('model-id').value.trim()
  const choice = c.models.find((m) => m.id === id)
  const generation = ++lookupGeneration
  clearTimeout(lookupTimer)
  if (choice || !id || c.discovery === 'listed') return renderLimits(c, choice)
  displayedModel = ''
  $('model-facts').hidden = true
  $('manual-limits').hidden = true
  $('save-channel').disabled = true
  text($('limit-note'), 'Checking the local model reference…')
  lookupTimer = setTimeout(async () => {
    let ref
    try {
      ref = await host.invoke('lookup', { id: c.id, model: id })
    } catch {}
    if (generation === lookupGeneration && $('configure').open)
      renderLimits(c, ref?.id === id ? ref : { id })
  }, 220)
}
$('model').onchange = $('model-id').oninput = () => {
  captureLimits()
  limits()
}
$('configure').onclose = () => {
  clearTimeout(lookupTimer)
  lookupGeneration++
  modelDrafts.clear()
  displayedModel = ''
}
function configure(id) {
  editing = id
  const c = saved(id)
  $('channel-type').textContent =
    (c.source === 'cc'
      ? 'CC Switch'
      : c.source === 'claude'
        ? 'Claude Platform'
        : c.source === 'chatgpt'
          ? 'ChatGPT plan'
          : c.provider) +
    ' · ' +
    new URL(c.baseUrl).origin
  $('remove').textContent = ['claude', 'chatgpt'].includes(c.source) ? 'Disconnect' : 'Remove'
  $('channel-name').value = c.label
  const manual = c.discovery !== 'listed'
  $('manual').hidden = !manual
  $('model-id').value = c.model
  $('model-id').required = manual
  $('model-id').disabled = !manual
  $('pick-model').hidden = manual
  $('model').disabled = manual
  $('model').replaceChildren(
    ...c.models.map((m) => new Option(m.id, m.id, false, m.id === c.model)),
  )
  text(
    $('model-note'),
    manual
      ? 'Could not retrieve /models. Check your credentials and retry, or enter an ID from your provider.'
      : '',
  )
  $('update-auth').textContent =
    c.source === 'api' ? 'Edit API' : c.source === 'cc' ? 'Reimport' : 'Reconnect'
  $('update-auth').onclick = () => {
    if (c.source === 'api') return showApi(c)
    if (c.source === 'cc') return act('import', { ids: [id] }, () => configure(id))
    oauth(c.source, id)
  }
  limits()
  text($('configure').querySelector('.error'))
  if (!$('configure').open) $('configure').showModal()
}
$('list-models').onclick = () => {
  captureLimits()
  const active = $('model').value
  const manual = $('model-id').value
  act('refresh', { id: editing }, () => {
    const name = $('channel-name').value
    configure(editing)
    if (!$('manual').hidden) $('model-id').value = manual
    else if (saved(editing).models.some((m) => m.id === active)) $('model').value = active
    limits()
    $('channel-name').value = name
    if (state.notice) errors(state.notice)
  })
}
const numeric = (id) => ($(id).disabled || !$(id).value ? null : Number($(id).value))
$('configure-form').onsubmit = (e) => {
  e.preventDefault()
  if ($('save-channel').disabled) return
  act(
    'configure',
    {
      id: editing,
      label: $('channel-name').value.trim(),
      model: $('manual').hidden ? $('model').value : $('model-id').value.trim(),
      maxOutput: numeric('max-output'),
      contextWindow: numeric('context-window'),
    },
    () => $('configure').close(),
  )
}
$('remove').onclick = () => confirmRemove(editing)
function confirmRemove(id) {
  editing = id
  const c = saved(id)
  const disconnect = c.source === 'chatgpt' && !c.issue
  $('remove-now').textContent = disconnect
    ? 'Sign out'
    : c.issue
      ? 'Forget account'
      : 'Remove channel'
  $('remove-text').textContent =
    (disconnect
      ? 'Sign out of ' +
        c.label +
        '? Kea will keep the account registration for future sign-in. You can forget it any time.'
      : 'Remove ' +
        c.label +
        ' from Kea? Your chats and original CC Switch settings will stay on this device.') +
    (state.started && c.id === state.active
      ? ' Removing the last active channel stops running work and closes chat.'
      : '')
  text($('removal').querySelector('.error'))
  $('removal').showModal()
}
$('remove-now').onclick = () =>
  act('remove', { id: editing }, () => {
    $('removal').close()
    if ($('configure').open) $('configure').close()
  })
for (const input of all('[name=guard]'))
  input.onchange = async () => {
    await act('protect', { protection: input.value })
    renderRules()
  }
function renderRules() {
  for (const el of all('[name=guard]')) el.checked = state.protection === el.value
}
function renderReports() {
  const c = saved($('check-channel').value)
  const entries =
    c?.reports.filter((r) => r.model === c.model && r.effort === $('check-effort').value) || []
  const list = $('reports')
  list.replaceChildren()
  if (!entries.length) list.append(make('p', 'No checks for this model and effort yet.'))
  for (const r of entries) {
    const row = make('article', null, 'report')
    const title = make('div', null, 'row')
    const label = r.mode === 'fingerprint' ? 'Fingerprint' : 'Reasoning'
    const status = {
      pass: 'Passed',
      inconclusive: 'Inconclusive',
      failed: 'Failed',
      review: 'Review',
    }[r.status]
    title.append(make('strong', label), make('span', status, 'tag ' + r.status))
    row.append(title)
    const summary =
      r.mode === 'reasoning'
        ? r.score != null
          ? r.correct + ' of ' + r.total + ' correct · ' + r.score + '%'
          : 'Incomplete run'
        : r.detected
          ? r.detected + ' · ' + r.match + ' · ' + Math.round(r.confidence * 100) + '% confidence'
          : 'No reliable attribution'
    row.append(make('p', summary))
    if (r.failed)
      row.append(
        make('p', 'The provider request failed. Check credentials and effort before retrying.'),
      )
    else if (r.reason) row.append(make('p', r.reason.replaceAll('_', ' ')))
    row.append(
      make(
        'small',
        new Date(r.date).toLocaleString() +
          ' · Seed ' +
          r.seed +
          ' · ' +
          r.completed +
          ' of ' +
          r.total +
          ' requests',
      ),
    )
    if (r.cases) {
      const details = make('details')
      details.append(make('summary', 'Problem results'))
      for (const item of r.cases) details.append(make('p', item.label + ' · ' + item.status))
      row.append(details)
    }
    row.append(
      button(
        'Reuse seed',
        () => {
          $('seed').value = r.seed
        },
        'quiet',
      ),
    )
    list.append(row)
  }
}
function renderChecks() {
  const picker = $('check-channel')
  const channels = state.channels.filter((c) => c.ready)
  const selected = saved(picker.value)?.ready ? picker.value : state.active
  picker.replaceChildren(
    ...channels.map((c) => new Option(c.label + ' · ' + c.model, c.id, false, c.id === selected)),
  )
  $('no-model').hidden = Boolean(channels.length)
  $('check-options').hidden = !channels.length
  updateEfforts()
  renderReports()
}
function updateEfforts() {
  const c = saved($('check-channel').value)
  const levels = c?.models.find((m) => m.id === c.model)?.efforts
  for (const item of $('check-effort').options) {
    item.hidden = Boolean(levels?.length && item.value !== 'auto' && !levels.includes(item.value))
    item.disabled = item.hidden
    if (item.hidden && item.selected) $('check-effort').value = 'auto'
  }
}
$('check-channel').onchange = () => {
  updateEfforts()
  renderReports()
}
$('check-effort').onchange = renderReports
for (const mode of ['fingerprint', 'reasoning'])
  $(mode).onclick = () => {
    const c = saved($('check-channel').value)
    const seed = $('seed').value.trim()
    if (seed && !/^[a-zA-Z0-9._:-]{1,64}$/.test(seed))
      return errors('Choose a short seed using letters, digits, periods, hyphens or underscores.')
    act('check', { mode, id: c.id, model: c.model, effort: $('check-effort').value, seed }, () =>
      $('reports').scrollIntoView({ block: 'nearest' }),
    )
  }
function render() {
  text($('alert'), state.locked || state.notice)
  $('version').textContent = state.version
  renderChannels()
  renderCC()
  renderRules()
  renderChecks()
  if (state.locked) for (const b of all('.body button,.body input,.body select')) b.disabled = true
}
async function sync() {
  try {
    state = await host.invoke('state')
    render()
  } catch {
    errors('Could not load your local profile. Reopen Kea to try again.')
  }
}
host.subscribe((event) => {
  if (event.kind === 'progress') {
    $('progress').max = event.total
    $('progress').value = event.completed
    $('operation').textContent = event.completed + ' of ' + event.total + ' requests finished.'
  }
  if (event.kind === 'changed' && !busy) void sync()
  if (event.kind === 'notice') text($('alert'), event.message)
})
void sync()
