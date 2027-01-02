const { contextBridge, ipcRenderer } = require('electron')

if (process.isMainFrame) {
  contextBridge.exposeInMainWorld('keaDesktop', {
    computer: (method) => ipcRenderer.invoke('kea:computer', method),
    invoke: (method, params) => ipcRenderer.invoke('kea:accounts', method, params),
    subscribe(listener) {
      const receive = (_, event) => listener(event)
      ipcRenderer.on('kea:changed', receive)
      return () => ipcRenderer.off('kea:changed', receive)
    },
  })
}
