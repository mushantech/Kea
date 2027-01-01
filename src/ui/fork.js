// Both the transcript and the context inspector fork a saved turn by ID.
'use strict'
const forkEditor = (() => {
  const get = (id) => document.getElementById(id)
  const dialog = get('forkEditor')
  const form = get('forkForm')
  const name = get('forkName')
  const status = get('forkStatus')
  const submit = get('forkSubmit')
  const cancel = get('forkCancel')
  const close = get('forkClose')
  const api = kea.sessions
  let selected, task

  kea.ui.subscribe((event) => {
    if (event.kind === 'workspace') selected = event.items.find((item) => item.id === event.session)
  })

  function open({ session, at, excerpt }) {
    if (dialog.open || !session || !at) return
    const source = selected?.id === session ? selected : null
    const title = source?.title || 'Current chat'
    get('forkSource').textContent = get('forkSource').title = title
    const preview = excerpt?.trim()
    get('forkPoint').textContent =
      preview && preview !== title.trim() ? preview.slice(0, 250) : 'Through the selected message'
    get('forkLocation').textContent = source?.workspace
      ? 'Shares files in ' + source.workspace.split('/').filter(Boolean).at(-1)
      : 'Starts with a new private folder'
    name.value = ''
    name.placeholder = Array.from('Fork · ' + title)
      .slice(0, 100)
      .join('')
    status.textContent = ''
    submit.querySelector('span').textContent = 'Create fork'
    task = { session, at, operation: api.operationId() }
    dialog.showModal()
    name.focus()
  }
  function lock(busy) {
    submit.disabled = cancel.disabled = close.disabled = name.readOnly = busy
    form.setAttribute('aria-busy', String(busy))
  }
  close.onclick = cancel.onclick = () => dialog.close()
  dialog.oncancel = (e) => {
    if (submit.disabled) e.preventDefault()
  }
  form.onsubmit = async (e) => {
    e.preventDefault()
    if (submit.disabled || !task || !dialog.open) return
    lock(true)
    const title = name.value.trim()
    try {
      // Remember the receipt: a retry after a naming or navigation error
      // must reopen the same child without creating another conversation.
      if (!task.child) {
        status.textContent = 'Creating fork…'
        const receipt = await api.fork(task)
        if (!receipt?.id) throw Error('No chat ID returned. Check your chats before retrying.')
        task.child = receipt.id
      }
      if (title && title !== task.savedName) {
        status.textContent = 'Saving the name…'
        await api.rename(task.child, title)
        task.savedName = title
      }
      status.textContent = 'Opening fork…'
      await api.open(task.child)
      dialog.close()
    } catch (error) {
      status.textContent = (task.child ? 'Fork created. ' : '') + error.message
      submit.querySelector('span').textContent = task.child ? 'Open fork' : 'Retry'
      name.focus()
    } finally {
      lock(false)
    }
  }
  return { open }
})()
