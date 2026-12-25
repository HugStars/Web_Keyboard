@echo off
chcp 936 >nul
setlocal
cd /d "%~dp0"
title Web_Keyboard 防火墙修复

net session >nul 2>&1
if %errorlevel%==0 goto :run

echo 正在请求管理员权限，请在弹出的 UAC 窗口点击“是”...
if exist "%~dp0fix-firewall.vbs" (
    wscript.exe "%~dp0fix-firewall.vbs"
    exit /b 0
)
powershell.exe -NoProfile -ExecutionPolicy Bypass -Command "Start-Process -FilePath '%~f0' -Verb RunAs"
if errorlevel 1 goto :elevfail
exit /b 0

:elevfail
echo.
echo 自动提权失败：请右键本 bat 文件，选择“以管理员身份运行”。
pause
exit /b 1

:run
echo 已获得管理员权限，正在修复 Web_Keyboard 防火墙规则...
echo.
powershell.exe -NoProfile -ExecutionPolicy Bypass -File "%~dp0fix-firewall.ps1" %*
if errorlevel 1 goto :fail
echo.
echo 修复完成。请重新启动 release 版 Web_Keyboard.exe，然后用手机扫码测试。
pause
exit /b 0

:fail
echo.
echo 修复失败，请查看上方错误信息。
pause
exit /b 1
