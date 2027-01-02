// Use only text nodes for untrusted content, including tool output.
'use strict'
function element(tag, text, cls) {
  const node = document.createElement(tag)
  if (text != null) node.textContent = text
  if (cls) node.className = cls
  return node
}
// Use GFM tokens only. Never insert parser-generated HTML into the chat.
function webTarget(value) {
  try {
    const url = new URL(value)
    if (['https:', 'http:'].includes(url.protocol)) return url.href
  } catch {} // Project paths are not URLs relative to the chat frame.
  return null
}
function mediaToken(t) {
  const href = webTarget(t.href)
  const label = t.text || t.href
  if (!href) {
    const image = t.tokens?.find((part) => part.type === 'image')
    if (image && image.href === t.href) return mediaToken(image)
    const item = projectFiles.token(t.href, image ? t.title : label, t.type)
    if (!item) return element('span', t.raw)
    if (!image) return item
    const group = element('span')
    group.append(mediaToken(image), item)
    return group
  }
  if (t.type === 'link') {
    const link = element('a')
    link.href = href
    link.target = '_blank'
    link.rel = 'noopener noreferrer'
    if (window.kea?.ui?.openExternal && !kea.preview) {
      link.addEventListener('click', (event) => {
        event.preventDefault()
        kea.ui.openExternal(href).catch((error) => {
          const status = element('span', error.message, 'note')
          link.after(status)
        })
      })
    }
    link.title = t.title || href
    if (t.tokens.some((part) => part.type === 'image')) {
      const group = element('span')
      renderTokens(group, t.tokens)
      link.textContent = t.title || href
      group.append(link)
      return group
    }
    renderTokens(link, t.tokens)
    return link
  }
  const box = element('span', null, 'md-media')
  const button = element('button', '加载图片')
  button.type = 'button'
  const status = element('span')
  status.setAttribute('role', 'status')
  box.append(element('strong', label || '图片'), element('code', href || t.href), button, status)
  function show(src) {
    const img = element('img')
    img.alt = t.text
    img.referrerPolicy = 'no-referrer'
    status.textContent = '正在加载…'
    img.onload = img.onerror = (event) => {
      if (event.type === 'load') box.replaceChildren(img)
      else status.textContent = '无法加载图片，请检查路径或访问权限。'
    }
    img.src = src
  }
  button.onclick = () => show(href)
  return box
}
function markdownTable(t) {
  const wrap = element('div', null, 'md-table')
  wrap.tabIndex = 0
  const table = element('table')
  const body = table.createTBody()
  function row(section, cells, tag) {
    const tr = section.insertRow()
    cells.forEach((cell, i) => {
      const td = element(tag)
      if (tag === 'th') td.scope = 'col'
      td.style.textAlign = t.align[i] || 'left'
      renderTokens(td, cell.tokens)
      tr.append(td)
    })
  }
  row(table.createTHead(), t.header, 'th')
  for (const cells of t.rows) row(body, cells, 'td')
  wrap.append(table)
  return wrap
}
function renderTokens(parent, tokens) {
  for (const t of tokens) {
    let node
    switch (t.type) {
      case 'space':
        continue
      case 'table':
        node = markdownTable(t)
        break
      case 'link':
      case 'image':
        node = mediaToken(t)
        break
      case 'code':
        node = element('pre', t.text)
        break
      case 'codespan':
        node = projectFiles.token(t.text, t.text, 'code') || element('code', t.text)
        break
      case 'list':
        node = element(t.ordered ? 'ol' : 'ul')
        if (t.ordered) node.start = t.start
        renderTokens(node, t.items)
        break
      case 'html':
        node = /^<br\s*\/?>$/i.test(t.raw) ? element('br') : t.raw
        break
      case 'escape':
        node = /^\\[()[\]]$/.test(t.raw) ? t.raw : t.text
        break
      case 'text':
        if (t.tokens) renderTokens(parent, t.tokens)
        else parent.append(t.text)
        continue
      case 'heading':
      case 'paragraph':
      case 'list_item':
      case 'blockquote':
      case 'strong':
      case 'em':
      case 'del':
      case 'br':
      case 'hr':
        node = element(
          { heading: 'h' + Math.min(4, t.depth + 1), paragraph: 'p', list_item: 'li' }[t.type] ||
            t.type,
        )
        renderTokens(node, t.tokens || [])
        break
      default:
        node = t.raw
    }
    parent.append(node)
  }
}
function markdown(node, source) {
  const tree = document.createDocumentFragment()
  try {
    renderTokens(tree, marked.lexer(source, { gfm: true }))
    projectFiles.mount(node, tree)
  } catch {
    node.replaceChildren(element('p', source))
  }
}
function output(data) {
  if (typeof data?.stdout !== 'string') return JSON.stringify(data, null, 2)
  const pieces = [
    data.stdout,
    data.stderr,
    data.truncated && '[output truncated]',
    data.timedOut && '[timed out]',
  ]
  pieces.push(data.exitCode == null ? 'No exit code' : 'Exit ' + data.exitCode)
  return pieces.filter(Boolean).join('\n').trimEnd()
}
