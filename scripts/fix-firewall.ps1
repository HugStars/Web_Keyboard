# 清理并重建 Web_Keyboard 的 Windows 防火墙入站规则（需管理员权限）
# 用法：右键以管理员身份运行，或由 fix-firewall.bat 自动提权调用
param(
    [string]$ExePath = ''
)

$ErrorActionPreference = 'Stop'
$Root = Split-Path -Parent $PSScriptRoot

# 收集实际存在的 Web_Keyboard.exe 路径：参数、运行中进程、release 构建、默认安装目录
$candidates = New-Object System.Collections.Generic.List[string]
if ($ExePath) { $candidates.Add($ExePath) }
try {
    Get-CimInstance Win32_Process -Filter "Name='Web_Keyboard.exe'" -ErrorAction SilentlyContinue |
        ForEach-Object { if ($_.ExecutablePath) { $candidates.Add($_.ExecutablePath) } }
} catch {
    # 忽略进程枚举失败
}
$candidates.Add((Join-Path $Root 'src-tauri\target\release\Web_Keyboard.exe'))
if ($env:LOCALAPPDATA) {
    $candidates.Add((Join-Path $env:LOCALAPPDATA 'Programs\Web_Keyboard\Web_Keyboard.exe'))
}
$existing = @($candidates |
    Where-Object { $_ } |
    ForEach-Object {
        try { [IO.Path]::GetFullPath($_) } catch { $_ }
    } |
    Where-Object { Test-Path -LiteralPath $_ -PathType Leaf } |
    Select-Object -Unique)
if ($existing.Count -eq 0) {
    throw '未找到 Web_Keyboard.exe，请重新构建或安装后再运行本脚本。'
}

# 删除所有 Web_Keyboard 相关入站规则（含旧路径、阻止规则和旧名称规则）
$removed = 0
Get-NetFirewallRule -Direction Inbound -ErrorAction SilentlyContinue | ForEach-Object {
    $rule = $_
    $app = $rule | Get-NetFirewallApplicationFilter -ErrorAction SilentlyContinue
    $program = if ($app) { [string]$app.Program } else { '' }
    $isExe = $program -and ($program -match '(?i)\\web_keyboard\.exe$')
    $isName = $rule.DisplayName -match '(?i)web[\s_-]?keyboard'
    if ($isExe -or $isName) {
        Remove-NetFirewallRule -InputObject $rule -ErrorAction SilentlyContinue
        $removed++
    }
}
Write-Host "已删除旧/冲突规则: $removed 条"

# 为每个存在的 exe 新建允许规则（所有配置文件、仅本地子网 TCP，与应用自动规则一致）
foreach ($exe in $existing) {
    New-NetFirewallRule `
        -DisplayName 'Web_Keyboard' `
        -Direction Inbound `
        -Program $exe `
        -Protocol TCP `
        -RemoteAddress LocalSubnet `
        -Action Allow `
        -Profile Any `
        -Enabled True | Out-Null
    Write-Host "已允许入站: $exe"
}

Write-Host ''
Write-Host '当前 Web_Keyboard 入站规则:'
Get-NetFirewallRule -Direction Inbound -ErrorAction SilentlyContinue | ForEach-Object {
    $rule = $_
    $app = $rule | Get-NetFirewallApplicationFilter -ErrorAction SilentlyContinue
    $program = if ($app) { [string]$app.Program } else { '' }
    if (($program -match '(?i)\\web_keyboard\.exe$') -or ($rule.DisplayName -match '(?i)web[\s_-]?keyboard')) {
        [PSCustomObject]@{
            Name    = $rule.DisplayName
            Action  = $rule.Action
            Enabled = $rule.Enabled
            Program = $program
        }
    }
} | Format-Table -AutoSize

Write-Host '本机监听端口:'
Get-NetTCPConnection -State Listen -ErrorAction SilentlyContinue |
    Where-Object { $_.LocalPort -ge 8765 -and $_.LocalPort -le 8790 } |
    Select-Object LocalAddress, LocalPort, OwningProcess |
    Format-Table -AutoSize
