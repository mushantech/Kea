// Read working context and the original transcript from the same session.
'use strict'
function createInspector({ current }) {
  const $ = (id) => document.getElementById(id)
  const modal = $('inspector'),
    body = $('memoryBody'),
    status = $('memoryStatus')
  const trigger = $('showMemory')
  let view = 'working',
    version = 0,
    timer
  const node = (tag, text, cls) => {
    const x = document.createElement(tag)
    if (text != null) x.textContent = text
    if (cls) x.className = cls
    return x
  }
  function row(label, text, tag, muted = false) {
    const card = node('section', null, 'memoryRow')
    if (muted) card.classList.add('removed')
    const line = node('div', null, 'rowTitle')
    line.append(node('strong', label))
    if (tag) line.append(node('span', tag, 'state'))
    card.append(line, node('div', text, 'memoryText'))
    return card
  }
  function detail(label, content, key) {
    const block = node('details')
    block.dataset.key = key
    block.append(node('summary', label), node('pre', content))
    return block
  }
  function blockText(block) {
    switch (block.type) {
      case 'image':
        return '[Image sent to model · pixels omitted]'
      case 'input_text':
      case 'text':
        return block.text
      case 'tool_result':
        return 'Tool result · ' + block.tool_use_id + '\n' + block.content
      case 'tool_use':
        return block.name + ' · ' + block.id + '\n' + JSON.stringify(block.input, null, 2)
      default:
        return JSON.stringify(block)
    }
  }
  function live(data) {
    status.textContent =
      'Model call ' + data.turn + ' · ' + data.model + ' · Captured at the last request'
    const system = data.system || data.messages.find((m) => m.role === 'system')?.content
    if (system) body.append(detail('System instructions', system, 'system'))
    if (data.tools?.length) body.append(detail('Available tools', data.tools.join(' · '), 'tools'))
    for (const message of data.messages) {
      if (message.role === 'system') continue
      if (message.type === 'function_call') {
        body.append(
          detail(message.name + ' · ' + message.call_id, message.arguments, message.call_id),
        )
        continue
      }
      if (message.type === 'function_call_output') {
        body.append(row('Tool result', message.output, message.call_id))
        continue
      }
      const role =
        { user: 'You / runtime', assistant: 'Kea', tool: 'Tool result' }[message.role] ||
        message.role
      const text = Array.isArray(message.content)
        ? message.content.map(blockText).join('\n\n')
        : message.content
      const card = row(role, text, message.tool_call_id)
      for (const call of message.tool_calls || []) {
        card.append(detail(call.function.name + ' · ' + call.id, call.function.arguments, call.id))
      }
      body.append(card)
    }
  }
  function saved(data) {
    status.textContent = data.active
      ? 'Last saved context · Waiting for the next model call'
      : 'What the next message will inherit · ' +
        data.items.length +
        (data.items.length === 1 ? ' item' : ' items')
    if (!data.items.length)
      body.append(node('p', 'No previous messages or notes are retained.', 'emptyMemory'))
    for (const item of data.items) {
      if (item.kind === 'note') body.append(row('Working note', item.text, 'Note'))
      else {
        const card = row('You', item.request)
        card.append(node('strong', 'Kea'), node('div', item.answer, 'memoryText'))
        body.append(card)
      }
    }
  }
  function record(data, original) {
    const present = new Set(data.sources.filter(Boolean))
    const selected = new Set(original.path)
    const left = original.history.filter(
      (e) => selected.has(e.id) && e.status === 'answered' && !present.has(e.id),
    )
    status.textContent =
      original.history.length +
      (original.history.length === 1 ? ' submission · ' : ' submissions · ') +
      present.size +
      ' retained' +
      (data.unlinked
        ? ' · Some older sources are unknown'
        : left.length
          ? ' · ' + left.length + ' no longer included in full'
          : '')
    if (!original.history.length)
      body.append(node('p', 'Your original messages and replies will appear here.', 'emptyMemory'))
    for (const [i, entry] of original.history.entries()) {
      const kept = present.has(entry.id)
      const tag = !selected.has(entry.id)
        ? kept
          ? 'Superseded · in context'
          : 'Superseded'
        : entry.status !== 'answered'
          ? entry.status
          : kept
            ? 'In context'
            : data.unlinked
              ? 'Unknown'
              : 'Out of context'
      const card = row('You · ' + (i + 1), entry.request, tag, !kept && entry.status === 'answered')
      const events = entry.events || []
      for (const e of events) {
        if (e.kind === 'steer')
          card.append(node('strong', 'You · Steer'), node('div', e.text, 'memoryText'))
      }
      if (entry.partialContext)
        card.append(node('small', 'Older checkpoint · Partial context', 'memoryChange'))
      const answer =
        entry.answer ||
        events
          .filter((e) => e.kind === 'text')
          .map((e) => e.text)
          .join('')
      if (answer) card.append(node('strong', 'Kea'), node('div', answer, 'memoryText'))
      if (entry.message) card.append(node('div', entry.message, 'memoryText'))
      const changes = events.filter((e) => e.kind === 'compact' || e.kind === 'context')
      for (const change of changes) {
        const text =
          change.kind === 'compact'
            ? 'Automatic compaction'
            : 'Context ' + change.status + ' · ' + change.before + ' → ' + change.after
        card.append(node('small', text, 'memoryChange'))
      }
      for (const change of entry.contextChanges || []) {
        card.append(
          node(
            'small',
            'Context selection · ' + change.before + ' → ' + change.after,
            'memoryChange',
          ),
        )
      }
      const footer = node('div', null, 'recordTools')
      if (events.length)
        footer.append(
          detail('Original events · ' + events.length, JSON.stringify(events, null, 2), entry.id),
        )
      if (entry.id && entry.status !== 'running') {
        const button = node('button', 'Fork here')
        button.title = 'Open a new branch through this message'
        const from = current()
        button.onclick = () =>
          forkEditor.open({ session: from, at: entry.id, excerpt: answer || entry.request })
        footer.append(button)
      }
      card.append(footer)
      body.append(card)
    }
  }
  async function load() {
    if (!modal.open) return
    const v = ++version,
      session = current()
    try {
      const [data, original] = await Promise.all([
        kea.sessions.context(session),
        view === 'original' ? kea.sessions.history(session) : null,
      ])
      if (v !== version || !modal.open || session !== current()) return
      const y = body.scrollTop
      const expanded = new Set(
        [...body.querySelectorAll('details[open]')].map((d) => d.dataset.key),
      )
      body.replaceChildren()
      $('inspectorEdit').hidden = Boolean(
        original || data.mode !== 'retained' || data.active || kea.preview,
      )
      if (original) record(data, original)
      else if (data.mode === 'inference') live(data)
      else saved(data)
      for (const d of body.querySelectorAll('details')) d.open = expanded.has(d.dataset.key)
      body.scrollTop = y
    } catch (e) {
      if (v !== version || e.name === 'AbortError') return
      status.textContent = e.message
      const retry = node('button', 'Reload context')
      retry.onclick = load
      body.replaceChildren(retry)
    }
  }
  function open(tab = 'working') {
    view = tab
    $('inspectorEdit').hidden = true
    for (const name of ['working', 'original'])
      $(name).setAttribute('aria-pressed', String(name === view))
    body.replaceChildren()
    status.textContent = 'Loading…'
    if (!modal.open) modal.showModal()
    load()
  }
  function accept(event) {
    if (event.kind === 'snapshot') trigger.disabled = false
    if (!modal.open) return
    if (
      [
        'snapshot',
        'turn',
        'completed',
        'error',
        'start',
        'disconnected',
        'contextChanged',
      ].includes(event.kind)
    ) {
      if (event.kind === 'disconnected') {
        status.textContent = 'Disconnected · Showing the last received context'
        return
      }
      clearTimeout(timer)
      timer = setTimeout(load, 30)
    }
  }
  trigger.onclick = () => open()
  $('inspectorEdit').onclick = () => {
    modal.close()
    openMemory()
  }
  $('closeMemory').onclick = () => modal.close()
  $('working').onclick = () => open('working')
  $('original').onclick = () => open('original')
  modal.onclose = () => {
    version++
    clearTimeout(timer)
    body.replaceChildren()
  }
  modal.onclick = (e) => {
    const b = modal.getBoundingClientRect()
    if (
      e.target === modal &&
      (e.clientX < b.left || e.clientY < b.top || e.clientX > b.right || e.clientY > b.bottom)
    )
      modal.close()
  }
  return {
    open,
    accept,
    reset() {
      trigger.disabled = true
      if (modal.open) modal.close()
    },
  }
}
