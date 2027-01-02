const { contextBridge, ipcRenderer } = require('electron')

if (process.isMainFrame) {
  contextBridge.exposeInMainWorld('keaDesktop', {
    readWorkspace: () => ipcRenderer.invoke('kea:workspace'),
    saveDraft: (key, value) => ipcRenderer.send('kea:draft', key, value),
    onWarning: (warn) => ipcRenderer.on('kea:warning', (_event, message) => warn(message)),
    openSettings: () => ipcRenderer.invoke('kea:settings'),
    openExternal(url) {
      if (!navigator.userActivation.isActive)
        return Promise.reject(new Error('Click the link to open it.'))
      return ipcRenderer.invoke('kea:link', url)
    },
  })
}
