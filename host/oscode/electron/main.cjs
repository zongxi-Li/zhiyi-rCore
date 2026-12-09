const { app, BrowserWindow, Menu, dialog, ipcMain, shell } = require('electron')
const { spawn } = require('node:child_process')
const { join } = require('node:path')
const { existsSync } = require('node:fs')

let window
let service
let origin
let quitting = false
let serviceExited = false

function launchHost() {
  const source = app.getAppPath()
  const renderer = app.isPackaged ? join(process.resourcesPath, 'renderer') : join(source, 'dist')
  const archive = app.isPackaged ? join(process.resourcesPath, 'guest', 'rcore-oscode-guest.tar')
    : join(source, 'guest', 'rcore-oscode-guest.tar')
  const python = process.platform === 'win32' ? join(source, '.venv', 'Scripts', 'python.exe')
    : join(source, '.venv', 'bin', 'python')
  const command = app.isPackaged ? join(process.resourcesPath, 'host', 'oscode-host.exe')
    : existsSync(python) ? python : 'python'
  const options = app.isPackaged ? [] : [join(source, 'host', 'main.py')]
  options.push('--renderer', renderer, '--guest-archive', archive, '--parent-stdin')
  const guestPort = process.env.OSCODE_GUEST_PORT
  if (guestPort) options.push('--guest-port', guestPort)

  return new Promise((resolve, reject) => {
    service = spawn(command, options, {
      stdio: ['pipe', 'pipe', 'pipe'], windowsHide: true,
      env: { ...process.env, PYTHONUTF8: '1' },
    })
    service.stdin.on('error', () => {})
    let stdout = ''
    let stderr = ''
    const timer = setTimeout(() => reject(new Error('等待 OScode 宿主服务启动超时')), 220_000)
    service.stderr.on('data', chunk => { stderr = (stderr + chunk).slice(-4096) })
    service.stdout.on('data', chunk => {
      stdout = (stdout + chunk).slice(-4096)
      const match = /(?:^|\n)OSCODE_READY (http:\/\/127\.0\.0\.1:[0-9]+)\r?\n/.exec(stdout)
      if (match) {
        clearTimeout(timer)
        resolve(match[1])
      }
    })
    service.once('error', cause => {
      clearTimeout(timer)
      serviceExited = true
      reject(cause)
    })
    service.once('close', code => {
      clearTimeout(timer)
      serviceExited = true
      if (!origin) {
        reject(new Error(stderr.trim() || '宿主服务退出（' + code + '）'))
      } else if (!quitting) {
        dialog.showErrorBox('OScode 连接中断', stderr.trim() || 'OScode 宿主服务已退出')
        app.quit()
      }
    })
  })
}

function openWindow() {
  window = new BrowserWindow({
    width: 1240, height: 830, minWidth: 630, minHeight: 570,
    backgroundColor: '#181818', show: false,
    title: 'OScode · rCore',
    titleBarStyle: 'hidden',
    titleBarOverlay: { color: '#202122', symbolColor: '#e0e0e0', height: 39 },
    webPreferences: {
      preload: join(__dirname, 'preload.cjs'),
      contextIsolation: true, nodeIntegration: false, sandbox: true, webviewTag: false,
    },
  })
  const contents = window.webContents
  const sameOrigin = url => {
    try { return new URL(url).origin === origin } catch { return false }
  }
  const validRenderer = url => sameOrigin(url) && new URL(url).pathname === '/'

  contents.setWindowOpenHandler(() => ({ action: 'deny' }))
  contents.on('will-navigate', (event, url) => { if (!validRenderer(url)) event.preventDefault() })
  contents.on('will-redirect', (event, url) => { if (!validRenderer(url)) event.preventDefault() })
  contents.on('will-attach-webview', event => event.preventDefault())
  contents.session.setPermissionRequestHandler((source, permission, callback, details) => {
    callback(source === contents && permission === 'clipboard-sanitized-write' && sameOrigin(details.requestingUrl))
  })
  contents.session.setPermissionCheckHandler((source, permission, requestingOrigin) =>
    source === contents && permission === 'clipboard-sanitized-write' && sameOrigin(requestingOrigin))

  ipcMain.handle('oscode:open-browser', event => {
    if (event.sender !== contents || !event.senderFrame ||
        event.senderFrame !== contents.mainFrame || !validRenderer(event.senderFrame.url)) {
      throw new Error('请求未来自 OScode 主窗口')
    }
    return shell.openExternal(origin)
  })
  window.once('ready-to-show', () => window.show())
  return window.loadURL(origin)
}

if (!app.requestSingleInstanceLock()) {
  app.quit()
} else {
  app.on('second-instance', () => {
    if (!window || window.isDestroyed()) return
    if (window.isMinimized()) window.restore()
    window.focus()
  })
  app.on('window-all-closed', () => app.quit())
  app.on('before-quit', event => {
    quitting = true
    if (!service || serviceExited) return
    event.preventDefault()
    if (service.stdin.writableEnded) return
    const timer = setTimeout(() => service.kill(), 15_000)
    service.once('close', () => {
      clearTimeout(timer)
      app.quit()
    })
    service.stdin.end()
  })

  app.whenReady().then(async () => {
    Menu.setApplicationMenu(null)
    origin = await launchHost()
    if (!quitting) await openWindow()
  }).catch(error => {
    if (!quitting) dialog.showErrorBox('无法启动 rCore OScode', error.message)
    app.quit()
  })
}
