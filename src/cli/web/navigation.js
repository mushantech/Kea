// This host owns the location, the selected chat and draft storage. The
// editable page owns how this information looks and which controls to show.
'use strict'
function createNavigation({ api, select, notify, post, draftOf, state }) {
  let selected = '',
    initial = '',
    previous,
    chats = [],
    version = 0,
    polling,
    updating = false
  const prefs = { theme: 'system', sidebar: 'open' }
  const allowed = { theme: ['system', 'dark', 'light'], sidebar: ['open', 'closed'] }
  const available = (id) => chats.find((c) => c.id === id && !c.archived)
  function render() {
    if (!selected) return
    const title = chats.find((c) => c.id === selected)?.title
    document.title = title ? title + ' · Kea' : 'Kea'
    post({
      kind: 'workspace',
      session: selected,
      items: chats,
      preferences: prefs,
      drafts: chats.filter((c) => draftOf(c.id).text).map((c) => c.id),
    })
  }
  function preference(key, value) {
    if (!Object.hasOwn(allowed, key) || !allowed[key].includes(value)) return
    prefs[key] = value
    state.write(key, value)
    render()
  }
  function show(id, replace = false, carry = false) {
    if (!available(id) || selected === id) return
    selected = id
    state.write('last', id)
    if (location.hash !== '#' + id)
      history[replace ? 'replaceState' : 'pushState'](null, '', '#' + id)
    document.getElementById('recovery').querySelector('a').href = '/?builtin#' + id
    select(id, carry)
    render()
  }
  async function refresh() {
    const current = ++version
    const data = await (await api('sessions')).json()
    if (current !== version) return
    initial = data.initial
    chats = data.items.sort((a, b) => b.updated - a.updated || a.id.localeCompare(b.id))
    const raw = JSON.stringify(chats)
    if (previous !== raw) {
      previous = raw
      render()
      post({ kind: 'sessionsChanged' })
    }
    clearTimeout(polling)
    if (chats.some((c) => c.active && c.id !== selected)) polling = setTimeout(sync, 1500)
  }
  async function mutate(body) {
    if (updating) throw Error('Another conversation change is pending. Try again in a moment.')
    updating = true
    try {
      const { id } = await (await api('sessions', body)).json()
      await refresh()
      return { id, fork: chats.find((c) => c.id === id)?.fork }
    } finally {
      updating = false
    }
  }
  async function create() {
    const { id } = await mutate({
      kind: 'new',
      parent: null,
      id: crypto.randomUUID().replaceAll('-', ''),
    })
    show(id, true)
  }
  async function leaveArchived() {
    const old = chats.find((c) => c.id === selected)
    if (!old?.archived || old.active || updating) return
    const next =
      chats.find((c) => !c.archived && c.workspace === old.workspace) ||
      chats.find((c) => !c.archived)
    if (next) show(next.id, true)
    else await create()
  }
  function sync() {
    if (!updating)
      refresh()
        .then(leaveArchived)
        .catch((e) => notify(e.message))
  }
  async function fromHash() {
    const choice = [
      location.hash.slice(1),
      state.read('last'),
      initial,
      chats.find((c) => !c.archived)?.id,
    ].find(available)
    if (choice) show(choice, true)
    else await create()
  }
  addEventListener('hashchange', () => fromHash().catch((e) => notify(e.message)))
  addEventListener('focus', () => {
    if (selected) sync()
  })
  return {
    async init(openIndex) {
      await state.restore()
      for (const [key, options] of Object.entries(allowed)) {
        const value = state.read(key)
        if (options.includes(value)) prefs[key] = value
      }
      await openIndex(refresh)
      await fromHash()
    },
    sync,
    render,
    mutate,
    leaveArchived,
    preference,
    async resolve(id, carry = false) {
      if (!available(id)) await refresh()
      if (!available(id)) throw Error('Chat unavailable. Check Archived or refresh the list.')
      return () => show(id, false, carry)
    },
  }
}
