$ErrorActionPreference = 'Stop'
$project = Split-Path -Parent $PSScriptRoot
Push-Location $project
try {
    $python = '.\.venv\Scripts\python.exe'
    & $python -m PyInstaller --noconfirm --clean --onedir --name oscode-host --distpath build/host --workpath build/pyinstaller --specpath build host/main.py
    if ($LASTEXITCODE) { throw 'OScode 宿主服务打包失败' }
} finally {
    Pop-Location
}
