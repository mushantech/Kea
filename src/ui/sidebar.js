// A stable journal binding is independent of its display title.
'use strict'
function createSidebar({ notify }) {
  const $ = (id) => document.getElementById(id)
  const narrow = matchMedia('(max-width: 820px)')
  const collapsed = new Set()
  let chats = [],
    selected = '',
    focused = null,
    preference,
    drafts = new Set()
  let updating = false,
    choosing = false
  const name = (path) => path?.split(/[\\/]/).filter(Boolean).at(-1) || 'Open folder'
  const $text = (kind, text, cls) => {
    const node = document.createElement(kind)
    node.textContent = text
    if (cls) node.className = cls
    return node
  }
  const icon = (id) => {
    const ns = 'http://www.w3.org/2000/svg'
    const svg = document.createElementNS(ns, 'svg')
    const use = document.createElementNS(ns, 'use')
    use.setAttribute('href', '#i-' + id)
    svg.setAttribute('aria-hidden', 'true')
    svg.append(use)
    return svg
  }
  const action = (symbol, label, callback) => {
    const b = document.createElement('button')
    b.title = label
    b.setAttribute('aria-label', label)
    b.append(icon(symbol))
    b.onclick = callback
    return b
  }
  const open = (show) => {
    $('side').hidden = !show
    $('expand').hidden = show
    $('shade').hidden = !show || !narrow.matches
    $('stage').inert = !$('shade').hidden
    if (narrow.matches && show) $('collapse').focus()
  }
  function resetLayout() {
    open(!narrow.matches && preference !== 'closed')
  }
  function toggle(state) {
    if (!narrow.matches) {
      preference = state ? 'open' : 'closed'
      kea.ui.preference('sidebar', preference)
    }
    open(state)
    if (!state) $('expand').focus()
  }
  $('expand').onclick = () => toggle(true)
  $('collapse').onclick = $('shade').onclick = () => toggle(false)
  narrow.addEventListener('change', resetLayout)
  resetLayout()
  const current = () => chats.find((c) => c.id === selected)
  function titles() {
    const item = current()
    const title = item?.title || 'New chat'
    const path = item?.workspace
    $('project').hidden = !path
    $('project').textContent = name(path)
    $('project').title = path || ''
    $('session').textContent = title
    $('session').title = title
    $('folder').querySelector('span').textContent = name(path)
    $('folder').title = path ? path + ' · Choose folder' : 'Open folder'
    $('folder').setAttribute('aria-label', path ? 'Choose folder · ' + name(path) : 'Open folder')
    document.title = title + ' · Kea'
    const origin = $('originChat')
    origin.hidden = !item?.fork
    if (item?.fork) {
      const parent = chats.find((c) => c.id === item.fork.session)
      origin.textContent = item.fork.partialContext ? 'Partial context' : 'Source chat'
      origin.title =
        (item.fork.partialContext
          ? 'Earlier checkpoints unavailable. Only verifiable exchanges were retained. '
          : '') +
        (parent?.archived
          ? 'Restore the original in Archived.'
          : 'Open original · ' + (parent?.title || item.fork.session))
      origin.onclick = () => {
        if (!parent || parent.archived) notify('Restore the original chat from Archived.')
        else show(parent.id)
      }
    }
    $('actions').disabled = !item
    $('new').disabled = $('mobileNew').disabled = updating || !item
  }
  function age(time) {
    const mins = Math.max(0, (Date.now() - time) / 60000)
    if (mins < 1) return ''
    if (mins < 60) return Math.floor(mins) + 'm'
    if (mins < 1440) return Math.floor(mins / 60) + 'h'
    if (mins < 10080) return Math.floor(mins / 1440) + 'd'
    return new Date(time).toLocaleDateString(undefined, { month: 'short', day: 'numeric' })
  }
  function item(chat) {
    const row = $text('div', '', 'chat')
    row.dataset.id = chat.id
    if (chat.id === selected) row.classList.add('selected')
    const btn = $text('button', '', 'chat-link')
    btn.title = chat.title
    if (chat.id === selected) btn.setAttribute('aria-current', 'page')
    btn.onclick = () => show(chat.id)
    const title = $text('span', chat.title, 'chat-title')
    btn.append(title)
    const sub = $text('span', age(chat.updated), 'age')
    if (chat.active) {
      sub.textContent = ''
      sub.classList.add('running')
      sub.setAttribute('aria-label', 'Running')
      sub.title = 'Running'
    } else if (drafts.has(chat.id)) {
      sub.textContent = 'Draft'
      sub.classList.add('unsent')
    }
    btn.append(sub)
    const more = action('more', 'Options for ' + chat.title, (e) => options(chat, e.currentTarget))
    more.className = 'more'
    more.setAttribute('aria-haspopup', 'dialog')
    row.append(btn, more)
    return row
  }
  function render() {
    titles()
    const q = $('search').value.trim().toLowerCase()
    const groups = new Map()
    const recent = $('recent')
    const projects = $('projects')
    recent.replaceChildren()
    projects.replaceChildren()
    let matches = 0,
      archived = 0
    for (const chat of chats) {
      if (chat.archived) {
        archived++
        continue
      }
      if (q && ![chat.title, chat.workspace, chat.id].some((s) => s?.toLowerCase().includes(q)))
        continue
      matches++
      if (!chat.workspace) {
        recent.append(item(chat))
        continue
      }
      if (!groups.has(chat.workspace)) groups.set(chat.workspace, [])
      groups.get(chat.workspace).push(chat)
    }
    for (const [path, list] of groups) {
      const group = $text('div', '', 'group')
      const row = $text('div', '', 'project-row')
      const fold = !q && collapsed.has(path)
      const b = $text('button', '', 'project-link')
      b.append(icon(fold ? 'folder' : 'open'), $text('span', name(path)))
      b.title = path
      b.setAttribute('aria-expanded', String(!fold))
      b.onclick = () => {
        if (fold) collapsed.delete(path)
        else collapsed.add(path)
        render()
      }
      row.append(
        b,
        action('plus', 'New chat in ' + name(path), () => create(list[0].id)),
      )
      group.append(row)
      if (!fold) for (const chat of list) group.append(item(chat))
      projects.append(group)
    }
    $('browse').hidden = !groups.size
    if (!q && !groups.size) {
      const b = action('folder', 'Choose a project folder', () => pick(false))
      b.append('Open folder')
      b.className = 'empty-folder'
      b.disabled = choosing
      projects.append(b)
    }
    $('count').textContent = archived ? String(archived) : ''
    $('none').hidden = matches > 0 || !q
    $('projects').parentElement.hidden = !projects.childElementCount
    $('recent').parentElement.hidden = Boolean(q) && !recent.childElementCount
  }
  async function show(id) {
    if (narrow.matches) open(false)
    if ($('search').value) stopSearch()
    if (selected !== id) await kea.sessions.open(id).catch((e) => notify(e.message))
  }
  async function change(run, after, report = notify) {
    if (updating) return
    updating = true
    titles()
    try {
      const { id } = await run()
      await after(id)
    } catch (e) {
      report(e.message)
    } finally {
      updating = false
      titles()
    }
  }
  function create(parent = selected) {
    return change(() => kea.sessions.create({ parent: parent || null }), show)
  }
  async function pick(carry) {
    if (choosing || updating) return
    choosing = true
    const controls = () => document.querySelectorAll('.open-folder,.empty-folder')
    controls().forEach((b) => (b.disabled = true))
    try {
      await kea.projects.choose({ carry })
    } catch (e) {
      notify(e.message)
    } finally {
      choosing = false
      controls().forEach((b) => (b.disabled = false))
    }
  }
  $('folder').onclick = () => pick(true)
  $('browse').onclick = () => pick(false)
  $('new').onclick = $('mobileNew').onclick = () => create()
  $('private').onclick = () => create(null)
  function search() {
    if ($('side').hidden) open(true)
    $('searchOpen').hidden = true
    $('searchField').hidden = false
    $('search').focus()
  }
  function stopSearch() {
    $('search').value = ''
    $('searchOpen').hidden = false
    $('searchField').hidden = true
    render()
  }
  $('searchOpen').onclick = search
  $('searchOpen').querySelector('kbd').textContent = /Mac|iPhone|iPad/.test(navigator.platform)
    ? '⌘ K'
    : 'Ctrl K'
  $('search').oninput = render
  $('search').onblur = () => {
    if (!$('search').value) {
      $('searchOpen').hidden = false
      $('searchField').hidden = true
    }
  }
  $('search').onkeydown = (e) => {
    if (e.key === 'Enter') $('groups').querySelector('.chat-link')?.click()
    if (e.key === 'Escape') {
      e.preventDefault()
      e.stopPropagation()
      stopSearch()
    }
  }
  function options(item, anchor) {
    if (!item) return
    focused = item
    $('hide').disabled = item.active
    $('hide').title = item.active ? 'Finish or stop this task before archiving.' : 'Archive chat'
    const box = anchor.getBoundingClientRect()
    const menu = $('context')
    menu.showModal()
    menu.style.left = Math.max(8, Math.min(innerWidth - menu.offsetWidth - 8, box.left - 20)) + 'px'
    menu.style.top =
      (box.bottom + menu.offsetHeight + 8 < innerHeight
        ? box.bottom + 3
        : box.top - menu.offsetHeight - 3) + 'px'
  }
  $('actions').onclick = () => options(current(), $('actions'))
  $('rename').onclick = () => {
    $('context').close()
    $('name').value = focused.title
    $('editError').hidden = true
    $('editor').showModal()
    $('name').select()
  }
  $('renameClose').onclick = $('cancel').onclick = () => $('editor').close()
  $('editForm').onsubmit = async (e) => {
    e.preventDefault()
    if (updating) return
    const editor = $('editor')
    const name = $('name')
    const buttons = editor.querySelectorAll('button')
    buttons.forEach((button) => (button.disabled = true))
    name.readOnly = true
    editor.oncancel = (event) => event.preventDefault()
    editor.setAttribute('aria-busy', 'true')
    await change(
      () => kea.sessions.rename(focused.id, $('name').value),
      () => $('editor').close(),
      (message) => {
        $('editError').textContent = message
        $('editError').hidden = false
      },
    )
    buttons.forEach((button) => (button.disabled = false))
    name.readOnly = false
    editor.oncancel = null
    editor.removeAttribute('aria-busy')
  }
  $('hide').onclick = async () => {
    $('context').close()
    const id = focused.id
    await change(
      () => kea.sessions.archive(id),
      () => notify('Chat archived. Restore it from Archived.'),
    )
  }
  $('archive').onclick = () => {
    const list = $('old')
    list.replaceChildren()
    for (const chat of chats.filter((c) => c.archived)) {
      const row = $text('div', '', 'old-row')
      const label = $text('span', chat.title)
      label.title = chat.title
      if (chat.workspace) label.append($text('small', name(chat.workspace)))
      const button = action('return', 'Restore ' + chat.title, () => {
        change(
          () => kea.sessions.restore(chat.id),
          (id) => {
            $('archived').close()
            show(id)
          },
          (message) => {
            $('archived').close()
            notify(message)
          },
        )
      })
      button.append('Restore')
      row.append(label, button)
      list.append(row)
    }
    if (!list.childElementCount) list.append($text('p', 'No archived chats yet.'))
    $('archived').showModal()
  }
  $('dismiss').onclick = () => $('archived').close()
  for (const dialog of [$('context'), $('archived')]) {
    dialog.addEventListener('click', (e) => {
      const rect = dialog.getBoundingClientRect()
      if (
        e.target === dialog &&
        (e.clientX < rect.left ||
          e.clientX > rect.right ||
          e.clientY < rect.top ||
          e.clientY > rect.bottom)
      )
        dialog.close()
    })
  }
  addEventListener('keydown', (e) => {
    if (document.querySelector('dialog[open]')) return
    if (e.key === 'Escape' && !$('shade').hidden) toggle(false)
    if ((e.ctrlKey || e.metaKey) && e.key.toLowerCase() === 'k') {
      e.preventDefault()
      search()
    }
  })
  return {
    search,
    accept(event) {
      const changed = selected !== event.session
      selected = event.session
      drafts = new Set(event.drafts)
      chats = event.items
      if (preference !== event.preferences.sidebar) {
        preference = event.preferences.sidebar
        resetLayout()
      }
      render()
      if (changed) $('groups').querySelector('.selected')?.scrollIntoView({ block: 'nearest' })
    },
  }
}
