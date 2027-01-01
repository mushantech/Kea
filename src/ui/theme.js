'use strict'
;(() => {
  const scheme = matchMedia('(prefers-color-scheme: dark)')
  const button = document.getElementById('theme-switch')
  const root = document.documentElement
  let theme = 'system'
  function render() {
    const dark = theme === 'dark' || (theme === 'system' && scheme.matches)
    root.dataset.theme = dark ? 'dark' : 'light'
    button.title = dark ? 'Switch to light mode' : 'Switch to dark mode'
    button.setAttribute('aria-label', button.title)
    button.setAttribute('aria-pressed', String(dark))
  }
  button.onclick = () => {
    // The workspace event acknowledges the saved choice before we paint it.
    kea.ui.preference('theme', root.dataset.theme === 'dark' ? 'light' : 'dark')
  }
  kea.ui.subscribe((event) => {
    if (event.kind === 'workspace' && event.preferences.theme !== theme) {
      theme = event.preferences.theme
      render()
    }
  })
  scheme.addEventListener('change', render)
  render()
})()
