# 构建后自动使用 UPX 压缩 release 可执行文件
param(
    [string]$ExePath = ''
)

$ErrorActionPreference = 'Stop'
$Root = Split-Path -Parent $PSScriptRoot
if (-not $ExePath) {
    $ExePath = Join-Path $Root 'src-tauri\target\release\Web_Keyboard.exe'
}
if (-not (Test-Path -LiteralPath $ExePath)) {
    Write-Error "未找到要压缩的文件: $ExePath"
    exit 1
}

# 查找可用的 upx.exe：环境变量、PATH、项目工具目录、常见包管理器目录，最后扫描非系统盘常见目录
function Find-Upx {
    $candidates = New-Object System.Collections.Generic.List[string]
    if ($env:UPX_EXE) { $candidates.Add($env:UPX_EXE) }
    $cmd = Get-Command upx.exe -ErrorAction SilentlyContinue | Select-Object -First 1
    if ($cmd) { $candidates.Add($cmd.Source) }
    $candidates.Add((Join-Path $Root 'tools\upx.exe'))
    $candidates.Add((Join-Path $Root 'scripts\upx.exe'))
    $candidates.Add((Join-Path $Root 'upx.exe'))
    $candidates.Add('C:\tools\upx.exe')
    $candidates.Add('C:\tools\upx\upx.exe')
    if ($env:ProgramFiles) { $candidates.Add((Join-Path $env:ProgramFiles 'upx\upx.exe')) }
    if (${env:ProgramFiles(x86)}) { $candidates.Add((Join-Path ${env:ProgramFiles(x86)} 'upx\upx.exe')) }
    if ($env:LOCALAPPDATA) { $candidates.Add((Join-Path $env:LOCALAPPDATA 'Microsoft\WinGet\Links\upx.exe')) }
    if ($env:USERPROFILE) { $candidates.Add((Join-Path $env:USERPROFILE 'scoop\shims\upx.exe')) }
    $candidates.Add('C:\ProgramData\chocolatey\bin\upx.exe')
    Get-PSDrive -PSProvider FileSystem -ErrorAction SilentlyContinue |
        Where-Object { $_.Root -match '^[A-Za-z]:\\$' -and $_.Root -notmatch '^C:' } |
        ForEach-Object {
            Get-ChildItem -LiteralPath $_.Root -Depth 2 -Filter 'upx.exe' -ErrorAction SilentlyContinue |
                ForEach-Object { $candidates.Add($_.FullName) }
        }
    foreach ($candidate in ($candidates | Select-Object -Unique)) {
        if (-not $candidate -or -not (Test-Path -LiteralPath $candidate -PathType Leaf)) { continue }
        try {
            & $candidate --version *> $null
            if ($LASTEXITCODE -eq 0) { return $candidate }
        } catch {
            # 该候选无法运行（例如需要管理员权限），继续尝试下一个
        }
    }
    return $null
}

$upx = Find-Upx
if (-not $upx) {
    Write-Warning '未找到 upx.exe，跳过 UPX 压缩（请将 upx.exe 加入 PATH 或设置环境变量 UPX_EXE）'
    exit 0
}

$before = (Get-Item -LiteralPath $ExePath).Length
Write-Host "使用 UPX 压缩: $ExePath"
& $upx --best --lzma -q $ExePath
if ($LASTEXITCODE -ne 0) {
    Write-Error "UPX 压缩失败，退出码 $LASTEXITCODE"
    exit $LASTEXITCODE
}
$after = (Get-Item -LiteralPath $ExePath).Length
Write-Host ("UPX 压缩完成: {0:N0} -> {1:N0} 字节" -f $before, $after)
