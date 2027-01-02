'use strict'
;(() => {
  const $ = (id) => document.getElementById(id)
  let connected = false,
    current = {},
    active = null,
    session = '',
    timer,
    dialogType,
    generation = 0
  const menu = $('menu')
  const refresh = $('refreshUI')
  refresh.title = 'Refresh interface · ' + (/Mac/.test(navigator.platform) ? '⌘R' : 'Ctrl+R')
  refresh.onclick = async () => {
    try {
      await kea.ui.refresh()
    } catch (error) {
      $('voice-status').textContent = error.message
    }
  }
  const choices = {
    access: [
      [
        'sandbox',
        'Sandbox',
        'Read and edit this project and your personal UI. Public web through a proxy.',
      ],
      [
        'offline',
        'Offline tools',
        'Same file access. Only your configured model can use the network.',
      ],
      [
        'approve',
        'Approve for me',
        'Check routine tools locally. Complex actions may need a paid review on this channel.',
      ],
      [
        'full',
        'Full access',
        'Run as your OS user. Read and change local files, use the network directly, and control your desktop. Tool results and requested screenshots go to your model provider.',
      ],
    ],
    work: [
      ['standard', 'Standard', 'Finish when the agent delivers a response.'],
      [
        'persistent',
        'Persistent',
        'Check the result against your goal, keep working and save progress. Stop or resume from the conversation.',
      ],
    ],
    effort: [
      ['auto', 'Auto', 'Use the model default.'],
      ['low', 'Low'],
      ['medium', 'Medium'],
      ['high', 'High'],
      ['xhigh', 'Extra high'],
      ['max', 'Max'],
    ],
  }
  const effortChoices = choices.effort
  const localChoices = choices.access.filter(([id]) => id === 'approve' || id === 'full')
  function setIsolation(value) {
    if (value === 'none' || value === 'wsl') {
      const limited =
        value === 'none'
          ? [
              'Chat only',
              'Manage conversations. Choose a local mode below to run Bash or use the desktop.',
            ]
          : [
              'WSL sandbox',
              'Run isolated tools in the configured Linux distribution, without network access.',
            ]
      choices.access = [['sandbox', ...limited], ...localChoices]
      if (current.access === 'offline') choices.access[0][0] = 'offline'
    }
  }
  function notify(message) {
    clearTimeout(timer)
    $('notice').hidden = !message
    $('notice').textContent = message
    if (message) timer = setTimeout(() => notify(''), 6500)
  }
  function update() {
    for (const name of ['model', 'effort', 'work', 'access']) {
      const btn = $(name)
      const label = choices[name]?.find((m) => m[0] === current[name])?.[1] || current[name]
      if (label) btn.querySelector('span').textContent = label
      btn.disabled = !connected || Boolean(active)
      btn.title = active
        ? 'Stop or finish the task to change settings'
        : {
            access: 'Permissions',
            model: current.channel || 'Model',
            effort: 'Reasoning effort',
            work: 'Work mode',
          }[name] +
          ' · ' +
          label
      btn.setAttribute('aria-label', btn.title)
      if (name === 'access' || name === 'work') btn.dataset.mode = current[name]
      if (name === 'model' && current.harnessGuarded)
        btn.title += ' · Harness activation paused. See Settings.'
    }
  }
  function positionMenu() {
    const source = $(dialogType)
    if (!source) return
    const b = source.getBoundingClientRect()
    if (innerWidth <= 540) {
      menu.removeAttribute('style')
      return
    }
    const left = Math.min(
      innerWidth - menu.offsetWidth - 12,
      Math.max(12, b.right - menu.offsetWidth),
    )
    const above = b.top - 10,
      below = innerHeight - b.bottom - 10
    menu.style.left = left + 'px'
    menu.style.top = above >= below ? 'auto' : b.bottom + 6 + 'px'
    menu.style.bottom = above >= below ? innerHeight - b.top + 6 + 'px' : 'auto'
    menu.style.maxHeight = Math.max(128, Math.max(above, below) - 8) + 'px'
  }
  addEventListener('resize', () => {
    if (menu.open) positionMenu()
  })
  function renderChoices() {
    const name = dialogType
    const items = $('items')
    const term = $('filter').value.trim().toLowerCase()
    items.replaceChildren()
    for (const [id, title, detail, needsSettings] of choices[name] || []) {
      if (term && !(title + ' ' + (detail || '')).toLowerCase().includes(term)) continue
      const button = document.createElement('button')
      const label = document.createElement('span')
      label.textContent = title
      button.append(label)
      if (detail) {
        const sub = document.createElement('small')
        sub.textContent = detail
        button.append(sub)
      }
      button.dataset.id = id
      button.setAttribute('aria-pressed', String(current[name] === id))
      button.onclick = async () => {
        menu.close()
        try {
          if (needsSettings) {
            await kea.settings.open()
            return
          }
          if (current[name] !== id)
            await {
              model: kea.settings.selectModel,
              effort: kea.settings.setEffort,
              work: kea.settings.setWork,
              access: kea.settings.setAccess,
            }[name](id)
        } catch (error) {
          notify(error.message)
        }
      }
      items.append(button)
    }
    if (!items.childElementCount) items.textContent = 'No matching models'
  }
  async function choose(name) {
    const n = ++generation
    dialogType = name
    $(name).setAttribute('aria-expanded', 'true')
    $('title').textContent = {
      model: current.channel ? 'Model · ' + current.channel : 'Select model',
      work: 'Work mode',
      access: 'Permissions',
      effort: 'Reasoning effort',
    }[name]
    $('foot').textContent = {
      model: 'Stored in your local profile.',
      effort: 'Choose a level supported by your model.',
      work: 'Separate from reasoning effort. Persistent can use additional model calls.',
      access: 'Applies to this running session in the terminal and browser. Resets on exit.',
    }[name]
    $('filter').hidden = name !== 'model'
    $('filter').value = ''
    $('items').textContent = 'Retrieving models…'
    menu.showModal()
    positionMenu()
    if (name === 'model') {
      $('filter').focus()
      try {
        const models = await kea.settings.models()
        if (generation !== n) return
        choices.model = models.map((m) => {
          const needsSettings = current.requiresOutput && !m.max_output
          const facts = [
            m.display_name !== m.id && m.display_name,
            m.context_window && compactCount(m.context_window) + ' context',
            m.max_output && compactCount(m.max_output) + ' output',
            needsSettings && 'Set output limit in Settings ↗',
          ]
          return [m.id, m.id, facts.filter(Boolean).join(' · '), needsSettings]
        })
        const selected = models.find((m) => m.id === current.model)
        if (selected?.context_window && typeof readLimit === 'function') {
          readLimit(selected)
          showContext()
        }
      } catch {
        if (generation === n)
          $('items').textContent =
            'Could not read /models. Check your provider or run kea init in the terminal.'
        return
      }
    }
    renderChoices()
    positionMenu()
    const selection = $('items').querySelector('[aria-pressed=true]')
    selection?.scrollIntoView({ block: 'nearest' })
    if (name !== 'model') selection?.focus()
  }
  for (const name of ['model', 'effort', 'work', 'access']) $(name).onclick = () => choose(name)
  $('filter').oninput = renderChoices
  $('close').onclick = () => menu.close()
  menu.onclose = () => {
    generation++
    $(dialogType).removeAttribute('aria-expanded')
    $('input')?.focus()
  }
  menu.addEventListener('click', (e) => {
    const box = menu.getBoundingClientRect()
    if (
      e.target === menu &&
      (e.clientX < box.x || e.clientX > box.right || e.clientY < box.y || e.clientY > box.bottom)
    )
      menu.close()
  })
  menu.addEventListener('keydown', (e) => {
    const options = Array.from($('items').children)
    if (!options.length) return
    if (e.target === $('filter') && e.key === 'Enter') {
      e.preventDefault()
      options[0].click()
      return
    }
    if (!['ArrowUp', 'ArrowDown'].includes(e.key)) return
    e.preventDefault()
    const i = options.indexOf(document.activeElement)
    options[(i + (e.key === 'ArrowUp' ? -1 : 1) + options.length) % options.length].focus()
  })

  $('settings-close').onclick = () => $('chat-settings').close()
  $('settings').onclick = async () => {
    try {
      if (!kea.preview && (await kea.settings.open())?.desktop) return
      const fields = $('chat-options')
      fields.replaceChildren()
      for (const [name, title] of Object.entries({
        model: 'Model',
        effort: 'Reasoning effort',
        work: 'Work mode',
        access: 'Permissions',
      })) {
        const button = document.createElement('button')
        const label = document.createElement('span')
        label.textContent =
          choices[name]?.find((item) => item[0] === current[name])?.[1] || current[name]
        button.append(title, label)
        button.disabled = Boolean(active) || !connected
        button.onclick = () => {
          $('chat-settings').close()
          choose(name)
        }
        fields.append(button)
      }
      $('chat-settings').showModal()
    } catch (error) {
      notify(error.message)
    }
  }
  const sidebar = createSidebar({ notify })
  const inspector = createInspector({ current: () => session })
  kea.ui.subscribe((e) => {
    switch (e.kind) {
      case 'workspace':
        session = e.session
        sidebar.accept(e)
        break
      case 'inspect':
        inspector.open(e.view)
        break
      case 'search':
        sidebar.search()
        break
    }
  })
  kea.subscribe((e) => {
    inspector.accept(e)
    if (e.kind === 'settings' || e.kind === 'snapshot') {
      choices.effort = e.supportedEfforts?.length
        ? effortChoices.filter(([id]) => id === 'auto' || e.supportedEfforts.includes(id))
        : effortChoices
    }
    switch (e.kind) {
      case 'snapshot':
        session = e.session
        connected = true
        active = e.active
        current = {
          model: e.model,
          access: e.access,
          effort: e.effort,
          work: e.work || 'standard',
          channel: e.channel,
          requiresOutput: e.requiresOutput,
          harnessGuarded: e.harnessGuarded,
        }
        setIsolation(e.isolatedShell)
        break
      case 'settings':
        current = {
          model: e.model,
          access: e.access,
          effort: e.effort,
          work: e.work || 'standard',
          channel: e.channel,
          requiresOutput: e.requiresOutput,
          harnessGuarded: e.harnessGuarded,
        }
        setIsolation(e.isolatedShell)
        break
      case 'start':
        active = e.id
        break
      case 'completed':
      case 'error':
        active = null
        break
      case 'disconnected':
        connected = false
        break
      default:
        return
    }
    update()
  })
})()
