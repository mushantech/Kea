// Match project references without treating tool output or code blocks as markup.
// The host resolves the path against the session's binding, never this page's URL.
'use strict'
const projectFiles = (() => {
  const images = /\.(avif|bmp|gif|ico|jpe?g|png|svg|webp)$/i
  const filename =
    /\.(avif|bmp|gif|ico|jpe?g|png|svg|webp|csv|tsv|pdf|txt|md|jsonl?|log|toml|ya?ml|html?|xml|css|jsx?|tsx?|rs|py|sh|go|c|cpp|h|mp[34]|wav|webm|zip|gz|tar|xlsx?|docx?|pptx?)$/i
  function token(raw, label, kind) {
    if (!raw || typeof raw !== 'string') return
    let path = raw
    if (kind !== 'code') {
      try {
        path = decodeURIComponent(raw.split(/[?#]/, 1)[0])
      } catch {
        return
      }
    } else if (!filename.test(path) || /[\n\r=;|<>]/.test(path)) return
    path = path.replace(/^(?:\.\/)+/, '')
    if (
      !path ||
      /[\\\x00-\x1f\x7f]/.test(path) ||
      path.split('/')[0].includes(':') ||
      path.split('/').some((part) => !part || part.startsWith('.'))
    )
      return
    const placeholder = element('span')
    placeholder.dataset.fileReference = ''
    placeholder.reference = { path, kind, label: label || path }
    return placeholder
  }
  function action(label, title, run) {
    const b = element('button', label)
    b.title = title
    b.type = 'button'
    b.setAttribute('aria-label', title)
    b.onclick = run
    return b
  }
  function icon(folder = false) {
    const ns = 'http://www.w3.org/2000/svg'
    const svg = document.createElementNS(ns, 'svg')
    svg.setAttribute('viewBox', '0 0 24 24')
    svg.setAttribute('aria-hidden', 'true')
    const path = document.createElementNS(ns, 'path')
    path.setAttribute(
      'd',
      folder
        ? 'M2.5 7V6a2 2 0 0 1 2-2h5l2.5 3h7.5a2 2 0 0 1 2 2v9a2 2 0 0 1-2 2h-15a2 2 0 0 1-2-2ZM3 10h18'
        : 'M12 3v12m-5-5 5 5 5-5M4 15v4a1 1 0 0 0 1 1h14a1 1 0 0 0 1-1v-4',
    )
    svg.append(path)
    return svg
  }
  function resource({ path, label }, preview) {
    const box = element('span', null, 'project-file')
    box.dataset.path = path
    const line = element('span', null, 'file-actions')
    const status = element('span', null, 'file-status')
    status.setAttribute('role', 'status')
    const downloadLabel = /^(download\b|下载)/i.test(label)
    let busy = false
    function run(method) {
      return async (event) => {
        if (busy) return
        const button = event.currentTarget
        busy = true
        button.disabled = true
        status.replaceChildren()
        try {
          await kea.files[method](path)
        } catch (e) {
          status.textContent = e.message
        } finally {
          button.disabled = false
          busy = false
        }
      }
    }
    const title = label === path || label === './' + path || downloadLabel ? path : label
    const open = action(title, 'Open ' + path, run('open'))
    open.className = 'file-open'
    if (title !== path && !title.includes(path)) open.append(element('span', path, 'file-name'))
    const save = action(downloadLabel ? label : null, 'Download ' + path, run('download'))
    save.className = 'file-download'
    save.prepend(icon())
    const manager = /Mac/.test(navigator.platform)
      ? 'Finder'
      : /Win/.test(navigator.platform)
        ? 'File Explorer'
        : 'file manager'
    const locate = action(null, 'Show in ' + manager + ' · ' + path, run('reveal'))
    locate.className = 'file-locate'
    locate.append(icon(true))
    line.append(open, save, locate)
    box.append(line, status)
    if (preview) {
      box.classList.add('file-image')
      const zoom = action(null, 'View image ' + path, run('open'))
      zoom.className = 'file-zoom'
      zoom.hidden = true
      const feedback = element('span', null, 'file-status')
      feedback.setAttribute('role', 'status')
      box.prepend(zoom, feedback)
      function failed(message) {
        zoom.hidden = true
        feedback.replaceChildren(message + ' ', action('Retry', 'Retry preview ' + path, load))
      }
      async function load() {
        feedback.textContent = 'Loading image…'
        try {
          const file = await kea.files.read(path)
          if (!box.isConnected) return
          if (!file.type.startsWith('image/')) return failed('Use Open to view this file.')
          const url = URL.createObjectURL(file)
          const img = element('img')
          img.alt = label
          img.decoding = 'async'
          img.onload = img.onerror = (e) => {
            URL.revokeObjectURL(url)
            if (e.type === 'error') return failed('Image preview unavailable.')
            zoom.hidden = false
            feedback.replaceChildren()
          }
          zoom.replaceChildren(img)
          img.src = url
        } catch (e) {
          failed(e.message)
        }
      }
      queueMicrotask(load)
    }
    return box
  }
  function mount(node, tree) {
    // Markdown is parsed again for each fragment of a streaming reply. Retain
    // the existing buttons and decoded images as long as their target matches.
    const existing = new Map()
    for (const item of node.querySelectorAll('.project-file')) {
      if (!existing.has(item.fileKey)) existing.set(item.fileKey, [])
      existing.get(item.fileKey).push(item)
    }
    const refs = Array.from(tree.querySelectorAll('[data-file-reference]'))
    const explicit = new Set(
      refs.filter((r) => r.reference.kind === 'image').map((r) => r.reference.path),
    )
    const seen = new Set()
    for (const mark of refs) {
      const ref = mark.reference
      const preview =
        ref.kind === 'image' ||
        (ref.kind === 'code' &&
          images.test(ref.path) &&
          !explicit.has(ref.path) &&
          !seen.has(ref.path))
      if (preview) seen.add(ref.path)
      const key = JSON.stringify([ref.path, ref.label, preview])
      const item = existing.get(key)?.shift() || resource(ref, preview)
      item.fileKey = key
      mark.replaceWith(item)
    }
    node.replaceChildren(tree)
  }
  return { token, mount }
})()
