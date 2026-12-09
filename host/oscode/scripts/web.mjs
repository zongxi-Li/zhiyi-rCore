import { spawn } from 'node:child_process'
import { existsSync } from 'node:fs'
import { fileURLToPath } from 'node:url'
import { join } from 'node:path'

const root = fileURLToPath(new URL('../', import.meta.url))
const venvPython = process.platform === 'win32' ? join(root, '.venv', 'Scripts', 'python.exe')
  : join(root, '.venv', 'bin', 'python')
const python = existsSync(venvPython) ? venvPython : 'python'
const child = spawn(python, [join(root, 'host', 'main.py'), '--browser', ...process.argv.slice(2)], {
  stdio: 'inherit', env: { ...process.env, PYTHONUTF8: '1' },
})
child.on('error', error => { console.error(error.message); process.exitCode = 1 })
child.on('exit', code => { process.exitCode = code ?? 1 })
