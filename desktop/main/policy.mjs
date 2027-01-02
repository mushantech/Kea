// The account bridge belongs to exactly one file, and the chat bridge to
// the Rust host page. A project, preview window or user UI never owns either.
export function serverRoot(url) {
  if (typeof url !== 'string' || !/^http:\/\/127\.0\.0\.1:[1-9]\d{0,4}\/$/.test(url)) return false
  return URL.canParse(url) && new URL(url).href === url
}

export function chatPage(url, root) {
  if (!root || typeof url !== 'string') return false
  const page = url.split('#', 1)[0]
  return page === root || page === root + '?builtin'
}

export function fromTop(event, window, accepts) {
  if (!window || window.isDestroyed() || event.sender !== window.webContents) return false
  const frame = event.senderFrame
  return Boolean(frame && frame === event.sender.mainFrame && accepts(frame.url))
}

export function webLink(value) {
  if (typeof value !== 'string' || /[\x00-\x20\\\x7f]/.test(value) || !/^https?:\/\//i.test(value))
    return
  const url = URL.parse(value)
  if (url && !url.username && !url.password && url.hostname) return url.href
}
