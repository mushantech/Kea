const { contextBridge, ipcRenderer } = require('electron')

if (process.isMainFrame) {
  contextBridge.exposeInMainWorld('keaDesktop', {
    openSettings: () => ipcRenderer.invoke('kea:settings'),
    openExternal(url) {
      if (!navigator.userActivation.isActive)
        return Promise.reject(new Error('Click the link to open it.'))
      return ipcRenderer.invoke('kea:link', url)
    },
  })
}
