'use strict'
const $ = (id) => document.getElementById(id)
const scroll = $('scroller')
const chat = $('conversation')
const input = $('input')
let connected = false,
  active = null,
  pending = null,
  current = null,
  segment = null
let pinned = true,
  started = 0,
  animation = 0,
  dirty = false
let tools = new Map()

const voice = $('voice')
const voiceStatus = $('voice-status')
let recognition = null
const turns = createTurnActions(() => {
  if (!connected) return 'Reconnect before sending your edit.'
  if (pending || active)
    return 'You can edit now. Wait for the current reply to finish before sending.'
  if (recognition) return 'Stop dictation before sending your edit.'
  return ''
})

function controls() {
  turns.controls()
  followControls()
  voice.disabled = input.disabled || !!pending
  $('send').disabled = !connected || !input.value.trim() || !!pending || !!recognition
  $('send').hidden = Boolean(active)
  $('stop').hidden = !active
  $('stop').disabled = !connected
  $('progress').hidden = !active
  input.placeholder = active ? 'Steer this reply…' : 'Message Kea…'
  input.style.height = 'auto'
  input.style.height = input.scrollHeight + 3 + 'px'
}
function paint() {
  animation = 0
  if (dirty && segment) {
    if (segment.kind === 'text') {
      segment.node.rawText = segment.text
      markdown(segment.node, segment.text)
    } else segment.node.textContent = segment.text
    dirty = false
  }
  if (pinned) scroll.scrollTop = scroll.scrollHeight
  $('latest').hidden = pinned || scroll.scrollHeight <= scroll.clientHeight
}
function schedule() {
  if (!animation) animation = requestAnimationFrame(paint)
}
function flush() {
  if (animation) cancelAnimationFrame(animation)
  if (dirty) paint()
  animation = 0
  segment = null
}
let retry
const retryButton = $('retry-now')
function phase(text) {
  retry = null
  retryButton.hidden = true
  $('phase').textContent = text
}
function retryStatus() {
  if (!retry) return
  const seconds = Math.max(0, Math.ceil((retry.retryAt - Date.now()) / 1000))
  $('phase').textContent =
    ({ network: 'Disconnected', rate: 'Rate limited', service: 'Service busy' }[retry.reason] ||
      'Waiting') +
    ' · ' +
    (seconds ? 'Retry in ' + seconds + 's' : 'Reconnecting') +
    ' (' +
    retry.attempt +
    '/' +
    retry.limit +
    ')'
  retryButton.hidden = !retry.ticket
  retryButton.disabled = !connected || !active || retry.clicked
}
retryButton.onclick = async () => {
  if (!retry?.ticket || !active || retry.clicked) return
  const attempt = retry
  attempt.clicked = true
  retryStatus()
  try {
    await kea.retry(active, attempt.ticket)
  } catch {
    if (retry === attempt) {
      attempt.clicked = false
      retryStatus()
    }
  }
}
function interruptedStream(event) {
  if (event.partial) {
    const partial = current.querySelectorAll('[data-stream="' + event.turn + '"]')
    if (partial.length) {
      const details = element('details', null, 'interrupted-stream')
      details.append(element('summary', 'Connection lost · partial reply'))
      for (const item of partial) {
        delete item.dataset.stream
        details.append(item)
      }
      current.append(details)
    }
  }
  retry = event
  retryStatus()
}
function begin(entry, live) {
  flush()
  document.body.classList.remove('empty')
  phase('Connecting')
  current?.querySelector('.resume-work')?.remove()
  current = element('article')
  current.dataset.id = entry.id
  if (entry.work === 'persistent' && !entry.replaces) current.dataset.work = 'persistent'
  const byline = element('div', 'Kea', 'byline')
  if (entry.work === 'persistent')
    byline.append(element('small', entry.resumes ? 'Persistent · resumed' : 'Persistent'))
  const rate = element('small', '', 'rate')
  byline.append(rate)
  startMetrics(rate, entry, live || entry.status === 'running')
  current.append(element('div', entry.request, 'user'), byline)
  turns.begin(current, entry)
  chat.append(current)
  tools = new Map()
  if (!live) return
  showContext()
  active = entry.id
  started = Date.now()
  $('clock').textContent = ''
  if (pending?.id === active) {
    if (!pending.queued && pending.text === input.value) input.value = ''
    pending = null
  }
  phase('Connecting')
  controls()
  schedule()
}
function append(event) {
  if (segment?.kind !== event.kind) {
    flush()
    const summary = event.kind === 'summary'
    const node = element('div', '', summary ? null : 'reply')
    if (summary) {
      const block = element('details', null, 'thinking')
      block.dataset.stream = event.turn
      block.open = true
      block.append(element('summary', 'Thinking'), node)
      current.append(block)
    } else {
      node.dataset.stream = event.turn
      current.append(node)
    }
    segment = { kind: event.kind, node, text: '' }
  }
  segment.text += event.text
  dirty = true
  phase(event.kind === 'summary' ? 'Thinking' : 'Responding')
}
function appendBash(widget) {
  let group = current.lastElementChild
  if (!group.classList.contains('bash-group')) {
    group = element('details', null, 'bash-group')
    const summary = element('summary')
    summary.append(element('code', '>_'), element('b'), element('span'))
    group.append(summary)
    current.append(group)
  }
  group.append(widget)
  updateBash(group)
}
function updateBash(group) {
  if (!group.classList.contains('bash-group')) return
  const count = group.childElementCount - 1
  const running = group.querySelectorAll(':scope > details:not([data-ok])').length
  const failed = group.querySelectorAll(':scope > details[data-ok="false"]').length
  const missing = group.querySelectorAll(':scope > details[data-ok="missing"]').length
  const status = group.firstElementChild.lastElementChild
  status.previousElementSibling.textContent =
    count + (count === 1 ? ' Bash command' : ' Bash commands')
  const labels = []
  if (running) labels.push(running + ' running')
  if (failed) labels.push(failed + ' failed')
  if (missing) labels.push(missing + ' incomplete')
  status.textContent = labels.join(' · ') || 'Done'
  status.classList.toggle('warning', !!(failed || missing))
}
function tool(event) {
  const widget = element('details')
  const summary = element('summary')
  const state = element('i', '○')
  const names = {
    bash: 'Bash',
    computer: 'Computer',
    install_tool: 'Install tool',
    browser: 'Browser',
    harness: 'Harness',
    sessions: 'Sessions',
  }
  summary.append(state, element('b', names[event.name] || event.name))
  if (event.approval === 'local') summary.title = 'Approved by local Rust rules · no review request'
  if (event.scope) summary.append(element('span', event.scope))
  const script = Array.isArray(event.steps) ? event.steps.join(' → ') : event.script || event.action
  if (event.name === 'computer' && event.target)
    summary.append(element('span', event.target === 'web' ? 'Web' : 'Window', 'tool-target'))
  if (script) summary.append(element('code', script.split('\n')[0]))
  widget.append(summary)
  if (script) widget.append(element('pre', script))
  tools.set(event.turn + '-' + event.index, { widget, state })
  if (event.name === 'bash') appendBash(widget)
  else current.append(widget)
  phase('Running ' + (names[event.name] || event.name))
}
function result(event) {
  const key = event.turn + '-' + event.index
  const item = tools.get(key)
  if (!item) return
  item.state.textContent = event.ok ? '✓' : '×'
  item.widget.dataset.ok = String(event.ok)
  if (event.name === 'computer' && Number.isFinite(event.output?.elapsedMs)) {
    const { elapsedMs, completed } = event.output
    const count = completed > 0 ? completed + (completed === 1 ? ' step · ' : ' steps · ') : ''
    item.widget
      .querySelector('summary')
      .append(element('span', count + elapsedMs.toLocaleString() + ' ms', 'tool-time'))
  }
  item.widget.append(element('pre', output(event.output)))
  item.widget.open = !event.ok
  updateBash(item.widget.parentElement)
  tools.delete(key)
  phase('Reading results')
}
function finish(event, replay) {
  phase('')
  for (const { state, widget } of tools.values()) {
    state.textContent = '–'
    widget.dataset.ok = 'missing'
    updateBash(widget.parentElement)
    widget.append(element('p', 'No result received.'))
  }
  tools.clear()
  if (event.kind === 'error') {
    for (const item of current.querySelectorAll('.steer[data-pending]')) {
      item.title = 'Interrupted before the next step'
      item.dataset.pending = 'interrupted'
    }
    current.append(element('div', event.message, 'error'))
    if (!replay && !input.value && !current.dataset.work) {
      input.value = current.querySelector('.user').textContent
      kea.draft(input.value)
    }
  }
  if (event.kind === 'completed') {
    turns.finish(current)
    receipt(current.querySelector('.byline'), current.dataset.id, event.cost)
  }
  if (
    current.dataset.work &&
    (event.kind === 'error' || ['blocked', 'paused', 'unverified'].includes(event.outcome))
  ) {
    const from = current.dataset.id
    const resume = element('button', 'Resume work', 'resume-work')
    resume.type = 'button'
    resume.onclick = async () => {
      if (active || pending || !connected) return
      resume.disabled = true
      try {
        await kea.sessions.resume(from)
      } catch (error) {
        resume.disabled = false
        voiceStatus.textContent = error.message
      }
    }
    current.append(resume)
  }
  if (event.tokens)
    current
      .querySelector('.byline')
      .append(element('small', event.tokens.toLocaleString() + ' tokens'))
  if (!replay) {
    showContext()
    active = null
    started = 0
    controls()
  }
}
function eventBody(e, replay = false) {
  if (e.kind !== 'text' && e.kind !== 'summary' && e.kind !== 'usage') flush()
  measure(e, replay)
  switch (e.kind) {
    case 'text':
    case 'summary':
      append(e)
      break
    case 'steer': {
      const bubble = element('div', e.text, 'user steer')
      bubble.dataset.operation = e.id
      if (e.pending) bubble.dataset.pending = 'true'
      bubble.title = e.pending ? 'Waiting for the next step' : 'Added to this request'
      current.append(bubble)
      if (!replay && pending?.id === e.id) {
        if (input.value === pending.text) input.value = ''
        pending = null
        controls()
      }
      break
    }
    case 'steered': {
      const bubble = current.querySelector('.steer[data-operation="' + CSS.escape(e.id) + '"]')
      if (bubble) {
        delete bubble.dataset.pending
        bubble.title = 'Added to this request'
      }
      break
    }
    case 'projectWait':
      phase('Waiting for another tool in this folder')
      break
    case 'session':
      if (e.partialContext)
        current.append(
          element(
            'p',
            'Older checkpoint unavailable. Only verifiable earlier exchanges were retained.',
            'note',
          ),
        )
      break
    case 'turn':
      phase('Waiting for model')
      break
    case 'tool':
      tool(e)
      break
    case 'result':
      result(e)
      break
    case 'review':
      phase(
        e.purpose === 'permission'
          ? e.fallback
            ? 'Reviewer unavailable · checking with ' + e.model
            : 'Reviewing ' + e.name + (e.model ? ' · ' + e.model : '')
          : 'Checking the goal',
      )
      break
    case 'retry':
      interruptedStream(e)
      break
    case 'retrying':
      phase('Reconnecting to model')
      break
    case 'approval':
    case 'checkpoint': {
      // Quiet local approvals stay in the journal and beside their tool.
      if (e.kind === 'approval' && e.source === 'local' && e.allowed) break
      const title =
        e.kind === 'approval'
          ? (e.allowed ? 'Approved' : 'Denied') +
            ' · ' +
            (e.model || (e.source === 'local' ? 'Local rules' : e.name))
          : {
              complete: 'Goal checked',
              continue: 'Continuing',
              blocked: 'Needs input',
              paused: 'Paused',
              unverified: 'Unverified',
            }[e.decision] || 'Progress'
      const note = element('div', null, 'work-note')
      if (e.allowed === false || ['blocked', 'paused', 'unverified'].includes(e.decision))
        note.classList.add('warning')
      note.append(element('strong', title), element('span', e.reason))
      current.append(note)
      phase(title)
      break
    }
    case 'inference':
      phase('Running kea-model')
      break
    case 'draft':
      phase('Preparing ' + e.name + ' · ' + e.bytes + ' B')
      break
    case 'compact':
    case 'context':
      turns.context(current, e)
      break
    case 'truncated':
      current.append(element('p', 'Continuing an interrupted reply', 'note'))
      break
    case 'method':
      {
        const parts = ['Rust harness', e.status]
        if (e.hidden?.length) parts.push('Hidden for this call · ' + e.hidden.join(', '))
        if (e.compact) parts.push('Compact ' + e.compact + '% on overflow')
        if (e.status === 'fallback' || e.status === 'failed')
          parts.push('Using the built-in policy')
        current.append(element('p', parts.join(' · '), 'note'))
      }
      break
    case 'interrupted':
      current.append(element('p', 'Previous task interrupted. Check the transcript.', 'note'))
      break
    case 'completed':
    case 'error':
      finish(e, replay)
      break
  }
}
function snapshot(e) {
  flush()
  resetMetrics(e)
  connected = !e.preview
  active = e.active
  const acknowledged =
    pending &&
    e.history.some(
      (item) =>
        item.id === pending.id ||
        item.events?.some((v) => v.kind === 'steer' && v.id === pending.id),
    )
  if (!input.value || (acknowledged && input.value === pending.text)) input.value = e.draft || ''
  pending = null
  started = active ? Date.now() : 0
  current = null
  chat.replaceChildren()
  document.body.classList.toggle('empty', !e.history.length)
  phase('Waiting for model')
  for (const item of e.history) {
    begin(item, false)
    const events = item.events || []
    if (!events.length && item.progress?.length) {
      const saved = element('details', null, 'note')
      saved.append(
        element('summary', 'Last saved progress'),
        element('pre', JSON.stringify(item.progress, null, 2)),
      )
      current.append(saved)
    }
    for (const event of events) eventBody(event, true)
    if (item.answer && !events.some((event) => event.kind === 'text'))
      eventBody({ kind: 'text', text: item.answer }, true)
    if (item.status === 'answered') eventBody({ kind: 'completed', ...item.stats }, true)
    else if (item.status !== 'running' || item.id !== active) {
      eventBody(
        {
          kind: 'error',
          message: item.message || 'No final receipt. Check your files before retrying.',
        },
        true,
      )
    }
  }
  if (Number.isFinite(e.contextTokens)) {
    used = e.contextTokens
    approximate = false
  }
  showContext()
  input.disabled = false
  retryStatus()
  controls()
  if (!document.querySelector('dialog[open]') && !matchMedia('(pointer:coarse)').matches)
    input.focus({ preventScroll: true })
  schedule()
}
setupWorkflow()
kea.subscribe((e) => {
  if (e.kind === 'sessionsChanged') return
  if (['snapshot', 'completed', 'error', 'contextChanged'].includes(e.kind)) refreshRetainedUsage()
  if (e.kind === 'contextChanged') return
  followEvent(e)
  turns.accept(e)
  switch (e.kind) {
    case 'focus':
      input.focus({ preventScroll: true })
      return
    case 'snapshot':
      snapshot(e)
      return
    case 'settings':
      readLimit(e)
      showContext()
      return
    case 'disconnected':
      connected = false
      phase('Reconnecting to Kea…')
      controls()
      return
    case 'rejected':
      const notice = voiceStatus
      pending = null
      controls()
      notice.textContent = e.message || 'Message not sent.'
      return
    case 'start':
      begin(e, true)
      return
    default:
      if (current) eventBody(e)
      schedule()
  }
})

input.addEventListener('input', () => {
  if (!recognition) voiceStatus.textContent = ''
  kea.draft(input.value)
  controls()
  schedule()
})
input.addEventListener('keydown', (e) => {
  if ((e.ctrlKey || e.metaKey) && e.key.toLowerCase() === 'k') {
    e.preventDefault()
    kea.search()
    return
  }
  if (e.key === 'Enter' && !e.shiftKey && !e.isComposing && e.keyCode !== 229) {
    e.preventDefault()
    if (!pending) $(active ? 'steer' : 'send').click()
  }
  if (e.key === 'Escape' && active) $('stop').click()
})
$('send').onclick = (e) => {
  e.preventDefault()
  if (recognition || pending || active || !connected || !input.value.trim()) return
  const text = input.value
  pending = { id: kea.send(text), text }
  pinned = true
  controls()
  input.focus({ preventScroll: true })
}
$('stop').onclick = () => {
  if (active) {
    pauseQueue()
    phase('Stopping')
    kea.stop(active)
  }
}
$('latest').onclick = () => {
  pinned = true
  schedule()
}
scroll.addEventListener('scroll', () => {
  pinned = scroll.scrollHeight - scroll.scrollTop - scroll.clientHeight < 48
  $('latest').hidden = pinned
})
// Reflowing a project image should only move readers who are following the stream.
new ResizeObserver(schedule).observe(chat)
addEventListener('resize', () => {
  controls()
  schedule()
})
setInterval(() => {
  retryStatus()
  if (started) $('clock').textContent = Math.floor((Date.now() - started) / 1000) + 's'
}, 1000)

function setVoice(session, message) {
  recognition = session
  voice.title = session ? 'Stop dictation' : 'Start dictation'
  voice.setAttribute('aria-label', voice.title)
  voice.setAttribute('aria-pressed', String(!!session))
  voiceStatus.textContent = message
  controls()
}

voice.onclick = () => {
  if (recognition) {
    voiceStatus.textContent = 'Finishing dictation…'
    const session = recognition
    session.stop()
    // A pending permission prompt can prevent the browser from firing end.
    setTimeout(() => {
      if (recognition !== session) return
      setVoice(null, 'Dictation stopped. Use keyboard dictation if microphone access is blocked.')
      session.abort()
    }, 3000)
    return
  }
  const Speech = window.SpeechRecognition || window.webkitSpeechRecognition
  const fallback = 'Voice input unavailable here. Use your keyboard’s dictation instead.'
  if (!Speech) {
    input.focus()
    return setVoice(null, fallback)
  }
  try {
    const session = new Speech()
    session.lang = navigator.language
    session.continuous = true
    session.interimResults = true
    let received = false
    session.onstart = () => {
      if (recognition === session) voiceStatus.textContent = 'Listening… Tap the mic to stop.'
    }
    session.onresult = (event) => {
      if (recognition !== session) return
      let preview = ''
      for (let i = event.resultIndex; i < event.results.length; i++) {
        const result = event.results[i]
        const text = result[0].transcript.trim()
        if (!text) continue
        if (!result.isFinal) {
          preview += text + ' '
          continue
        }
        const before = input.value.slice(0, input.selectionStart)
        const after = input.value.slice(input.selectionEnd)
        const prefix = /[\p{L}\p{N}]$/u.test(before) && /^[\p{L}\p{N}]/u.test(text) ? ' ' : ''
        const suffix = /^[\p{L}\p{N}]/u.test(after) ? ' ' : ''
        input.setRangeText(prefix + text + suffix, input.selectionStart, input.selectionEnd, 'end')
        received = true
        input.dispatchEvent(new Event('input', { bubbles: true }))
      }
      voiceStatus.textContent = preview || 'Listening… Tap the mic to stop.'
    }
    session.onerror = ({ error }) => {
      if (recognition !== session) return
      const errors = {
        'not-allowed':
          'Microphone access blocked. Check site permissions or use keyboard dictation.',
        'audio-capture': 'No microphone available. Check your audio settings.',
        'no-speech': 'No speech detected. Try again.',
        network: 'Speech service unavailable. Check your connection or use keyboard dictation.',
      }
      setVoice(null, errors[error] || fallback)
      input.focus()
    }
    session.onend = () => {
      if (recognition !== session) return
      setVoice(null, received ? '' : 'No speech detected. Try again.')
      input.focus({ preventScroll: true })
    }
    setVoice(session, 'Starting microphone…')
    session.start()
  } catch {
    setVoice(null, fallback)
    input.focus()
  }
}
