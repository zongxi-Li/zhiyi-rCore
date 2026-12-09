const { contextBridge, ipcRenderer } = require('electron')

contextBridge.exposeInMainWorld('oscodeDesktop', {
  openBrowser: () => ipcRenderer.invoke('oscode:open-browser'),
})
