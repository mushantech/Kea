'use strict'
// Follow-ups belong to this open chat only. A snapshot never pumps the queue.
let backlog = [],
  paused = false,
  redirecting = null,
  queueSession
function followControls() {
  $('follow').hidden = !active
  $('enqueue').disabled = $('steer').disabled =
    !connected || !!pending || !!recognition || !!redirecting || !input.value.trim()
  input.title = active
    ? 'Enter to queue · Shift + Enter for a new line'
    : 'Enter to send · Shift + Enter for a new line'
}
function drawQueue() {
  if (queueSession) kea.queue(backlog)
  const box = $('outbox')
  box.hidden = !backlog.length
  box.replaceChildren()
  if (!backlog.length) return
  const header = element('div')
  const toggle = element('button', paused ? 'Resume' : 'Pause')
  toggle.onclick = () => {
    paused = !paused
    drawQueue()
    if (!paused) pump()
  }
  header.append(
    element('strong', `${paused ? 'Paused' : 'Queued'} · ${backlog.length} · this tab only`),
    toggle,
  )
  box.append(header)
  backlog.forEach((item, i) => {
    const row = element('div'),
      text = element('span', item.text)
    text.title = item.text
    const remove = element('button', 'Remove')
    remove.disabled = item === pending?.queued || item === redirecting
    remove.onclick = () => {
      backlog.splice(i, 1)
      drawQueue()
      controls()
    }
    row.append(text, remove)
    box.append(row)
  })
}
function pauseQueue() {
  if (backlog.length) paused = true
  drawQueue()
}
function pump() {
  if (paused || active || pending || !connected || !backlog.length) return
  if (document.querySelector('dialog[open]') || recognition) return pauseQueue()
  const queued = backlog[0]
  pending = { id: kea.send(queued.text, { operation: queued.id }), queued, text: queued.text }
  pinned = true
  drawQueue()
  controls()
}
function followEvent(e) {
  if (e.kind === 'snapshot' || e.kind === 'disconnected') {
    if (e.kind === 'snapshot') {
      queueSession = e.session
      backlog = e.queue || []
    }
    redirecting = null
    $('redirect').close()
    pauseQueue()
    if (e.kind === 'snapshot') queueMicrotask(drawQueue)
  } else if (e.kind === 'start' && pending?.queued && pending.id === e.id) {
    if (pending.queued.pauseAfter) paused = true
    backlog = backlog.filter((x) => x !== pending.queued)
    drawQueue()
  } else if (e.kind === 'rejected') pauseQueue()
  else if (e.kind === 'completed' || e.kind === 'error') {
    $('redirect').close()
    const restart = redirecting
    if (e.kind === 'error' && !restart) pauseQueue()
    queueMicrotask(() => {
      redirecting = null
      if (restart && e.kind === 'completed') restart.text = restart.guidance
      drawQueue()
      pump()
    })
  }
}
function setupWorkflow() {
  $('cancelRestart').onclick = () => $('redirect').close()
  $('enqueue').onclick = () => {
    if (!active || $('enqueue').disabled) return
    if (!backlog.length) paused = false
    backlog.push({ id: kea.sessions.operationId(), text: input.value })
    input.value = ''
    input.dispatchEvent(new Event('input'))
    drawQueue()
    input.focus()
  }
  $('steer').onclick = () => {
    const id = active,
      guidance = input.value
    $('guidance').textContent = guidance
    $('redirect').showModal()
    $('restart').onclick = () => {
      $('redirect').close()
      if (!connected || !id || id !== active || guidance !== input.value) return
      const request = current.querySelector('.user').textContent
      redirecting = {
        id: kea.sessions.operationId(),
        guidance,
        pauseAfter: paused && backlog.length > 0,
        text:
          request +
          '\n\nUpdated guidance (the previous attempt was interrupted; check existing progress first):\n' +
          guidance,
      }
      backlog.unshift(redirecting)
      paused = false
      input.value = ''
      input.dispatchEvent(new Event('input'))
      drawQueue()
      phase('Stopping to restart')
      kea.stop(id)
    }
  }
  $('editMemory').onclick = () => {
    $('meter-dialog').close()
    openMemory()
  }
  $('discard').onclick = () => $('memory').close()
}

let memoryVisit = 0
async function openMemory(at) {
  const visit = ++memoryVisit,
    api = kea.sessions
  const dialog = $('memory'),
    blocks = $('blocks'),
    status = $('editMemoryStatus')
  const save = $('saveMemory'),
    add = $('newNote'),
    cancel = $('discard')
  blocks.replaceChildren()
  status.textContent = 'Loading working context…'
  save.disabled = add.disabled = true
  dialog.showModal()
  const currentVisit = () => visit === memoryVisit && dialog.open
  try {
    if (active || pending) throw Error('Wait for the reply to finish, then reopen this editor.')
    const state = await api.context()
    if (!currentVisit()) return
    if (state.mode !== 'retained')
      throw Error('Working context is busy. Try again after the reply.')
    const rows = []
    let operation, target
    function changed() {
      operation = undefined
      status.textContent = ''
      save.disabled = !rows.some((r) => r.changed())
    }
    function block(item, index, source, fresh = false) {
      // Reopen our own note as a reply block without parsing user text as delimiters.
      const header = item.text?.match(/^Edited exchange \[([^\]\n]+)\] \((\d+)\)\nUser: /)
      if (header) {
        const body = item.text.slice(header[0].length),
          length = Number(header[2])
        const divider = '\nAssistant (edited): '
        if (body.startsWith(divider, length)) {
          source = header[1]
          item = { request: body.slice(0, length), answer: body.slice(length + divider.length) }
        }
      }
      const exchange = typeof item.request === 'string'
      const row = element('details')
      const summary = element('summary')
      const field = element('textarea')
      const label = exchange ? 'Assistant reply' : 'Note'
      summary.textContent = `${label} · ${(exchange ? item.request : item.text || 'New note').slice(0, 90)}`
      row.append(summary)
      if (exchange) row.append(element('p', item.request), element('strong', 'Assistant reply'))
      field.setAttribute('aria-label', label)
      field.rows = exchange ? 9 : 5
      field.value = exchange ? (item.answer ?? '') : (item.text ?? '')
      const original = field.value
      const remove = element('button', 'Remove from context')
      row.append(field, remove)
      blocks.append(row)
      let removed = false
      remove.onclick = () => {
        removed = !removed
        field.disabled = removed
        row.classList.toggle('removed', removed)
        remove.textContent = removed ? 'Undo removal' : 'Remove from context'
        changed()
      }
      field.oninput = changed
      rows.push({
        changed: () => fresh || removed || field.value !== original,
        selection() {
          if (removed) return []
          if (!fresh && field.value === original) return [{ index }]
          if (!field.value.trim()) {
            row.open = true
            field.focus()
            throw Error('Enter text or choose Remove from context.')
          }
          // The host accepts notes, not fabricated assistant messages.
          const text = exchange
            ? `Edited exchange [${source || 'unlinked'}] (${item.request.length})\nUser: ${item.request}\nAssistant (edited): ${field.value}`
            : field.value
          return [{ text }]
        },
      })
      if (fresh || (at && source === at)) {
        row.open = true
        target = field
      }
    }
    state.items.forEach((item, i) => block(item, i, item.source ?? state.sources?.[i]))
    status.textContent = ''
    if (at && !target) {
      const chatState = await api.read()
      if (!currentVisit()) return
      const turn = chatState.history.find((t) => t.id === at)
      if (!turn) throw Error('This reply is no longer on the active branch.')
      block(
        {
          request: turn.request,
          answer:
            turn.answer ??
            (turn.events || [])
              .filter((e) => e.kind === 'text')
              .map((e) => e.text)
              .join(''),
        },
        null,
        at,
        true,
      )
      status.textContent = 'No linked exchange found. Saving will append this as a new note.'
      save.disabled = false
    }
    target?.focus()
    add.disabled = false
    add.onclick = () => {
      block({ text: '' }, null, null, true)
      changed()
      target.focus()
    }
    save.onclick = async () => {
      try {
        if (active || pending || !connected)
          throw Error('Wait until the chat is connected and idle.')
        const items = rows.flatMap((r) => r.selection())
        operation ??= api.operationId()
        blocks.inert = true
        save.disabled = add.disabled = cancel.disabled = true
        dialog.oncancel = (e) => e.preventDefault()
        status.textContent = 'Saving…'
        await api.setContext({ version: state.version, items, operation })
        dialog.close()
        voiceStatus.textContent = 'Working context updated. Original replies preserved.'
        refreshRetainedUsage()
      } catch (error) {
        status.textContent = error.message
      } finally {
        blocks.inert = false
        dialog.oncancel = null
        save.disabled = add.disabled = cancel.disabled = false
      }
    }
  } catch (error) {
    if (currentVisit()) status.textContent = error.message
  }
}
