param(
    [ValidateSet('doctor', 'build-dev', 'verify', 'build-guest', 'web')]
    [string]$Action = 'doctor',
    [string]$Proxy = '',
    [string]$DevImage = 'zhiyi-rcore-local-dev:2026',
    [ValidateSet('basic','smoke','capability','context','foundation','loop','knowledge','lease')]
    [string]$Mode = 'basic',
    [ValidateRange(1,100)][int]$Repeats = 3
)
$ErrorActionPreference = 'Stop'
$repoRoot = Split-Path -Parent $PSScriptRoot

function Invoke-Native([string]$File, [string[]]$Arguments) {
    & $File @Arguments
    if ($LASTEXITCODE -ne 0) { throw "$File failed with exit code $LASTEXITCODE" }
}

if ($Action -eq 'doctor') {
    Write-Output "Repository: $repoRoot"
    foreach ($name in @('docker','wsl','node','npm.cmd','python')) {
        $command = Get-Command $name -ErrorAction SilentlyContinue
        if ($command) { Write-Output "$name : $($command.Source)" }
        else { Write-Output "$name : MISSING" }
    }
    Invoke-Native 'docker' @('version','--format','{{.Server.Version}}')
    Invoke-Native 'docker' @('image','ls','--format','{{.Repository}}:{{.Tag}} {{.Size}}')
    Invoke-Native 'node' @('--version')
    Invoke-Native 'python' @('--version')
    exit
}

Invoke-Native 'docker' @('info','--format','{{.ServerVersion}}')
$proxyArguments = @()
if ($Proxy) {
    $proxyArguments = @('--build-arg',"HTTP_PROXY=$Proxy",'--build-arg',"HTTPS_PROXY=$Proxy")
}
if ($Action -eq 'build-dev') {
    Invoke-Native 'docker' (@('build','--progress=plain','-f',
        (Join-Path $repoRoot 'docker/local-dev.Dockerfile'),'-t',$DevImage) + $proxyArguments + @($repoRoot))
} elseif ($Action -eq 'verify') {
    $runArguments = @('run','--rm','--mount',"type=bind,source=$repoRoot,target=/workspace")
    if ($Proxy) { $runArguments += @('-e',"HTTP_PROXY=$Proxy",'-e',"HTTPS_PROXY=$Proxy") }
    $runArguments += @($DevImage,'python3','os/scripts/agent-phase1-verify.py',
        '--mode',$Mode,'--repeats',"$Repeats",'--output-dir',"os/target/local-$Mode")
    Invoke-Native 'docker' $runArguments
} elseif ($Action -eq 'build-guest') {
    Invoke-Native 'docker' (@('build','--progress=plain','-f',
        (Join-Path $repoRoot 'host/oscode/guest/Dockerfile'),
        '--build-arg',"RCORE_BUILD_IMAGE=$DevImage",'-t','rcore-oscode-guest:local') + $proxyArguments + @($repoRoot))
} elseif ($Action -eq 'web') {
    $hostRoot = Join-Path $repoRoot 'host/oscode'
    $hostPython = Join-Path $hostRoot '.venv/Scripts/python.exe'
    if (!(Test-Path -LiteralPath $hostPython)) { throw 'Create host/oscode/.venv and install the locked Python dependencies first.' }
    if (!(Test-Path -LiteralPath (Join-Path $hostRoot 'dist/index.html'))) { throw 'Run npm ci and npm run build in host/oscode first.' }
    Invoke-Native $hostPython @((Join-Path $hostRoot 'host/main.py'),'--browser')
}
