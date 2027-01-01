// The turn ID and current head come from host receipts. Never infer a branch
// from the message's position or from the wording of a correction.
'use strict'
function createTurnActions(editBlocker) {
  const sessions = kea.sessions
  const dialog = element('dialog')
  dialog.id = 'turnEditor'
  dialog.setAttribute('aria-labelledby', 'turnTitle')
  const title = element('strong', 'Edit message')
  title.id = 'turnTitle'
  const info = element(
    'p',
    'Kea will reply from this point. The original message and later replies stay in Context → Original record.',
  )
  const field = element('textarea')
  field.setAttribute('aria-label', 'Revised message')
  field.rows = 6
  const status = element('div')
  status.setAttribute('role', 'status')
  const footer = element('footer')
  const cancel = element('button', 'Cancel'),
    apply = element('button', 'Save & send')
  const review = element('button', 'Review changes')
  footer.append(cancel, review, apply)
  dialog.append(title, info, field, status, footer)
  document.body.append(dialog)
  let session,
    head,
    edit,
    busy = false,
    ready = false,
    visible = new Set()
  const icon = (d) => {
    const ns = 'http://www.w3.org/2000/svg'
    const svg = document.createElementNS(ns, 'svg')
    svg.setAttribute('viewBox', '0 0 24 24')
    svg.setAttribute('aria-hidden', 'true')
    const path = document.createElementNS(ns, 'path')
    path.setAttribute('d', d)
    svg.append(path)
    return svg
  }
  function controls() {
    if (!edit) return
    cancel.disabled = field.readOnly = busy
    const changed = edit.head !== head
    review.hidden = !changed || !ready || busy || !visible.has(edit.at)
    const blocker = editBlocker()
    apply.disabled =
      busy ||
      !ready ||
      changed ||
      !!blocker ||
      !visible.has(edit.at) ||
      !field.value.trim() ||
      field.value === edit.original
    if (busy) return
    if (!ready || blocker) {
      status.dataset.blocked = 'true'
      status.textContent = blocker || 'Wait for the current request or reconnect before sending.'
      return
    }
    if (status.dataset.blocked) {
      delete status.dataset.blocked
      status.textContent = ''
    }
    if (!visible.has(edit.at))
      status.textContent =
        'This message was replaced. Copy your draft before closing, then edit a message in the current chat.'
    else if (changed)
      status.textContent = 'The chat changed. Review the new messages before replacing them.'
  }
  function draft() {
    if (!edit) return
    edit.text = field.value
    sessions.draftEdit(edit)
  }
  function show(entry, previous) {
    edit = previous
      ? { ...previous, original: entry.request }
      : {
          original: entry.request,
          at: entry.id,
          head,
          text: entry.request,
          operation: sessions.operationId(),
        }
    field.value = edit.text
    status.textContent = ''
    controls()
    dialog.showModal()
    field.focus()
    field.setSelectionRange(field.value.length, field.value.length)
  }
  review.onclick = async () => {
    const seen = head,
      pending = edit
    try {
      await sessions.inspect('original')
      if (pending !== edit || head !== seen || !ready) return
      edit.head = seen
      edit.operation = sessions.operationId()
      draft()
      status.textContent = 'Save & send will replace the later messages in this chat.'
      controls()
    } catch (error) {
      status.textContent = error.message
    }
  }
  function dismiss(clear = true) {
    edit = null
    if (clear) sessions.draftEdit(null)
    dialog.close()
  }
  field.oninput = () => {
    status.textContent = ''
    edit.operation = sessions.operationId()
    controls()
    draft()
  }
  field.onkeydown = (e) => {
    if (e.key === 'Enter' && !e.shiftKey && !e.isComposing && e.keyCode !== 229) {
      e.preventDefault()
      if (!apply.disabled) apply.click()
    }
  }
  dialog.oncancel = (e) => {
    e.preventDefault()
    if (!busy) dismiss()
  }
  cancel.onclick = () => dismiss()
  apply.onclick = async () => {
    if (!edit || busy || apply.disabled) return
    const pending = edit
    busy = true
    status.textContent = 'Waiting for Kea…'
    controls()
    try {
      const receipt = await sessions.edit(edit)
      if (!receipt.accepted) throw Error('No receipt. Review the chat before trying again.')
      if (pending === edit) dismiss(false)
    } catch (error) {
      if (pending === edit) status.textContent = error.message
    } finally {
      busy = false
      controls()
    }
  }
  function begin(article, entry) {
    if (!entry.id || !sessions) return
    article.dataset.turn = entry.id
    const actions = element('div', null, 'turnActions')
    if (entry.replaces) {
      const label = element('button', 'Edited')
      label.title = 'View the original conversation'
      label.onclick = () => sessions.inspect('original')
      actions.append(label)
    }
    const button = element('button', 'Edit message', 'editTurn')
    button.prepend(icon('M4 16 16 4a2.8 2.8 0 0 1 4 4L8 20l-5 1 1-5ZM14 6l4 4'))
    button.onclick = () => {
      if (!busy) show(entry)
    }
    actions.append(button)
    article.querySelector('.user').after(actions)
  }
  function finish(article) {
    const at = article.dataset.turn
    if (!at || article.querySelector('.forkTurn')) return
    const actions = element('div', null, 'turnActions afterTurn')
    const button = element('button', 'Fork chat', 'forkTurn')
    button.title = 'Create a new chat through this reply'
    button.prepend(
      icon(
        'M5 7a2.5 2.5 0 1 0 0-5 2.5 2.5 0 0 0 0 5M19 7a2.5 2.5 0 1 0 0-5 2.5 2.5 0 0 0 0 5M12 22a2.5 2.5 0 1 0 0-5 2.5 2.5 0 0 0 0 5M5 7v2q0 3 3 3h8q3 0 3-3V7M12 12v5',
      ),
    )
    const source = session
    let operation, child
    const notice = element('span')
    notice.setAttribute('role', 'status')
    button.onclick = async () => {
      if (button.disabled) return
      button.disabled = true
      try {
        if (!child) {
          notice.textContent = 'Creating chat…'
          operation ??= sessions.operationId()
          const result = await sessions.fork({ at, session: source, operation })
          if (!result?.id) throw Error('No chat ID returned. Check your chats before retrying.')
          child = result.id
        }
        notice.textContent = 'Chat created. Opening…'
        await sessions.open(child)
        notice.textContent = 'Chat created. If it didn’t open, try again.'
      } catch (error) {
        notice.textContent =
          (child ? 'Chat created, but could not open it: ' : 'Fork failed: ') + error.message
      } finally {
        if (child) button.lastChild.textContent = 'Open fork'
        button.disabled = false
      }
    }
    const editReply = element('button', 'Edit context')
    editReply.prepend(icon('M4 16 16 4a2.8 2.8 0 0 1 4 4L8 20l-5 1 1-5ZM14 6l4 4'))
    editReply.title = 'Edit this assistant reply in working memory'
    editReply.onclick = () => openMemory(at)
    actions.append(editReply, button, notice)
    article.append(actions)
  }
  function context(article, event) {
    const text =
      event.kind === 'compact'
        ? 'Working context compacted'
        : 'Context ' +
          event.status +
          ' · ' +
          event.before +
          ' → ' +
          event.after +
          (event.after === 1 ? ' item' : ' items')
    const label = element('button', text, 'turnChange')
    label.title = 'Compare working context with the original record'
    label.onclick = () => sessions.inspect('original')
    article.append(label)
  }
  function accept(e) {
    if (e.kind === 'snapshot') {
      session = e.session
      head = e.history.at(-1)?.id
      ready = !e.active && !e.preview
      visible = new Set(e.history.map((item) => item.id))
      if (edit && visible.has(edit.operation)) dismiss(false)
      if (!edit && e.editDraft && !visible.has(e.editDraft.operation))
        show(e.history.find((entry) => entry.id === e.editDraft.at) || {}, e.editDraft)
    } else if (e.kind === 'start') {
      head = e.id
      visible.add(head)
      ready = false
    } else if (e.kind === 'completed' || e.kind === 'error') ready = true
    else if (e.kind === 'disconnected') ready = false
    else return
    if (edit && ready && !busy) status.textContent = ''
    controls()
  }
  return { begin, finish, context, accept, controls }
}
