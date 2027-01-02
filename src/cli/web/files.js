// Open only a host-created viewer. Never navigate to a project URL or run
// a file as HTML. The browser fetches the bytes through the authenticated API.
'use strict'
function downloadFile(file, doc = document) {
  const a = doc.createElement('a')
  const url = doc.defaultView.URL.createObjectURL(
    file.slice(0, file.size, 'application/octet-stream'),
  )
  a.download = file.name
  a.href = url
  doc.body.append(a)
  a.click()
  a.remove()
  doc.defaultView.setTimeout(() => doc.defaultView?.URL.revokeObjectURL(url), 60000)
}

async function viewFile(tab, file, path) {
  if (tab.closed) return
  const doc = tab.document
  const tag = (type, text) => {
    const node = doc.createElement(type)
    if (text != null) node.textContent = text
    return node
  }
  doc.title = file.name + ' · Kea'
  doc.documentElement.lang = 'en'
  const style = tag('link')
  style.rel = 'stylesheet'
  style.href = new URL('viewer.css', location.origin).href
  doc.head.append(style)
  const bar = tag('header'),
    title = tag('strong', path),
    save = tag('button', 'Download')
  title.title = path
  save.onclick = () => downloadFile(file, doc)
  bar.append(title, save)
  const content = tag('main')
  doc.body.replaceChildren(bar, content)
  if (/^(image|video|audio)\//.test(file.type)) {
    const kind = file.type.split('/')[0]
    const media = tag(kind === 'image' ? 'img' : kind)
    if (kind === 'image') {
      media.alt = file.name
      media.onclick = () => media.classList.toggle('actual')
    } else media.controls = true
    media.onerror = () =>
      content.replaceChildren(
        tag('p', 'Preview unavailable. Download the original to open it locally.'),
      )
    media.src = tab.URL.createObjectURL(file)
    content.append(media)
    return
  }
  if (
    file.type === 'application/pdf' ||
    file.type === 'application/zip' ||
    (await file.slice(0, 4096).text()).includes('\0')
  ) {
    content.append(tag('p', 'Download the original file to open it in a local application.'))
    return
  }
  const pre = tag('pre')
  content.append(pre)
  // Render long logs and data sets incrementally without truncating downloads.
  let offset = 0
  const decoder = new TextDecoder()
  const more = tag('button', 'Show more')
  async function next() {
    more.disabled = true
    const part = file.slice(offset, offset + 256 * 1024)
    offset += part.size
    const end = offset >= file.size
    pre.append(decoder.decode(await part.arrayBuffer(), { stream: !end }))
    more.disabled = false
    if (end) more.remove()
    else content.append(more)
  }
  more.onclick = next
  await next()
}

async function projectFile(api, session, method, path, same) {
  if (
    typeof path !== 'string' ||
    !path ||
    path.startsWith('/') ||
    path.includes('\\') ||
    /^[a-z][a-z\d+.\-]*:/i.test(path) ||
    /[\x00-\x1f\x7f]/.test(path) ||
    path.split('/').some((p) => !p || (p !== '.' && p.startsWith('.')))
  )
    throw Error('Choose a relative file path in the current project.')
  const name = path.split('/').at(-1)
  if (method !== 'readFile' && !navigator.userActivation.isActive)
    throw Error('Click the file action in this chat.')
  if (method === 'revealFile') {
    if (!same()) throw Error('Open the chat containing this file.')
    return (await api('reveal/' + session, { path })).json()
  }
  let tab
  if (method === 'openFile') {
    tab = window.open('about:blank', '_blank')
    if (!tab) throw Error('Allow this tab to open a file, or click Download.')
    tab.opener = null
    tab.document.title = name
    tab.document.body.textContent = 'Opening ' + name + '…'
  }
  try {
    const res = await api('file/' + session, { path })
    const data = await res.blob()
    if (!same()) {
      tab?.close()
      return
    }
    const file = new File([data], name, { type: data.type })
    if (method === 'readFile') return file
    if (tab) await viewFile(tab, file, path)
    else downloadFile(file)
    return { name, size: file.size, type: file.type }
  } catch (error) {
    if (tab && !tab.closed) tab.close()
    throw error
  }
}
