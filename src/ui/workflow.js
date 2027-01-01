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
  $('restartClose').onclick = $('cancelRestart').onclick = () => $('redirect').close()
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
  $('memoryClose').onclick = $('discard').onclick = () => $('memory').close()
  // Keep the active note visible as the viewport or validation message changes.
  const blocks = $('blocks')
  new ResizeObserver(() => {
    if (blocks.contains(document.activeElement)) revealField(document.activeElement)
  }).observe(blocks)
}

function revealField(field) {
  const card = field.closest('details')
  const target = card && card.offsetHeight <= $('blocks').clientHeight ? card : field
  target.scrollIntoView({ block: 'nearest' })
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
    cancel = $('discard'),
    close = $('memoryClose')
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
    const empty = element(
      'p',
      'No messages are retained. Add a note to guide the next reply.',
      'empty-context',
    )
    if (!state.items.length) blocks.append(empty)
    function changed() {
      operation = undefined
      status.textContent = ''
      save.disabled = !rows.some((r) => r.changed())
    }
    function block(item, index, source, fresh = false) {
      empty.remove()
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
      const caption = element('span', '', 'context-preview')
      const labelNode = element('span', exchange ? 'You' : 'Note', 'context-kind')
      if (!exchange) labelNode.classList.add('note-kind')
      const mark = element('span', '', 'context-change')
      summary.append(labelNode, caption, mark)
      const area = element('div', null, 'context-input')
      const bar = element('div', null, 'context-label')
      const fieldTitle = element('label', exchange ? 'Kea’s reply' : 'Working note')
      field.id = 'contextText' + rows.length
      fieldTitle.htmlFor = field.id
      field.setAttribute('aria-label', label)
      field.rows = exchange ? 5 : 3
      field.placeholder = exchange
        ? 'Revise the reply for future messages…'
        : 'What should Kea remember?'
      field.value = exchange ? (item.answer ?? '') : (item.text ?? '')
      const original = field.value
      const remove = element('button', null, 'remove-item')
      const action = element('span')
      const svg = document.createElementNS('http://www.w3.org/2000/svg', 'svg')
      const use = document.createElementNS(svg.namespaceURI, 'use')
      svg.setAttribute('aria-hidden', 'true')
      svg.append(use)
      remove.append(svg, action)
      bar.append(fieldTitle, remove)
      area.append(bar, field)
      row.append(summary, area)
      blocks.append(row)
      let removed = false
      function render() {
        caption.textContent = exchange
          ? item.request
          : field.value.trim().slice(0, 120) || 'New note'
        mark.textContent = removed
          ? 'Removed'
          : fresh
            ? 'New'
            : field.value !== original
              ? 'Edited'
              : ''
        field.disabled = removed
        row.classList.toggle('removed', removed)
        action.textContent = removed ? 'Undo removal' : 'Remove'
        remove.setAttribute('aria-label', removed ? 'Undo removal' : 'Remove from context')
        use.setAttribute('href', removed ? '#i-return' : '#i-delete')
      }
      remove.onclick = () => {
        removed = !removed
        render()
        changed()
      }
      field.oninput = () => {
        render()
        changed()
      }
      render()
      rows.push({
        changed: () => (fresh ? !removed : removed || field.value !== original),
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
    function focusField() {
      if (!target) return
      target.focus({ preventScroll: true })
      revealField(target)
    }
    focusField()
    add.disabled = false
    add.onclick = () => {
      block({ text: '' }, null, null, true)
      changed()
      focusField()
    }
    save.onclick = async () => {
      if (save.disabled) return
      try {
        if (active || pending || !connected)
          throw Error('Wait until the chat is connected and idle.')
        const items = rows.flatMap((r) => r.selection())
        operation ??= api.operationId()
        dialog.setAttribute('aria-busy', 'true')
        blocks.inert = true
        save.disabled = add.disabled = cancel.disabled = close.disabled = true
        dialog.oncancel = (e) => e.preventDefault()
        status.textContent = 'Saving…'
        await api.setContext({ version: state.version, items, operation })
        dialog.close()
        voiceStatus.textContent = 'Working context updated. Original replies preserved.'
        refreshRetainedUsage()
      } catch (error) {
        status.textContent = error.message
      } finally {
        dialog.removeAttribute('aria-busy')
        blocks.inert = false
        dialog.oncancel = null
        save.disabled = add.disabled = cancel.disabled = close.disabled = false
      }
    }
  } catch (error) {
    if (currentVisit()) status.textContent = error.message
  }
}
