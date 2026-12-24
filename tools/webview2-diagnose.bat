@echo off
chcp 65001 >nul 2>&1
title C盘管家 - WebView2 环境诊断
setlocal DisableDelayedExpansion
set "DISKBUTLER_DIAG_SCRIPT=%~f0"

:: 自动请求管理员权限
net session >nul 2>&1
if %errorlevel% neq 0 (
    echo 正在请求管理员权限...
    powershell -NoProfile -Command "Start-Process -FilePath $env:DISKBUTLER_DIAG_SCRIPT -Verb RunAs" 2>nul
    exit /b
)

set "REPORT=%USERPROFILE%\Desktop\disk-butler-webview2-report.txt"

echo ============================================ > "%REPORT%"
echo   C盘管家 WebView2 环境诊断报告            >> "%REPORT%"
echo   生成时间: %date% %time%                   >> "%REPORT%"
echo ============================================ >> "%REPORT%"
echo. >> "%REPORT%"

:: ========== 1. 系统信息 ==========
echo [1/7] 正在收集系统信息（可能需要30秒）...
echo [1/7] 系统信息 >> "%REPORT%"
echo -------------------------------------------- >> "%REPORT%"
systeminfo | findstr /C:"OS 名称" /C:"OS 版本" /C:"系统类型" /C:"处理器" >> "%REPORT%" 2>nul
if errorlevel 1 (
    systeminfo | findstr /C:"OS Name" /C:"OS Version" /C:"System Type" /C:"Processor" >> "%REPORT%" 2>nul
)
echo. >> "%REPORT%"

:: ========== 2. 当前用户 ==========
echo [2/7] 正在检查当前用户...
echo [2/7] 当前用户 >> "%REPORT%"
echo -------------------------------------------- >> "%REPORT%"
echo "用户名: %USERNAME%" >> "%REPORT%"
echo "用户目录: %USERPROFILE%" >> "%REPORT%"
echo 是否管理员: 是 >> "%REPORT%"
echo. >> "%REPORT%"

:: ========== 3. WebView2 文件检查 ==========
echo [3/7] 正在检查 WebView2 文件目录...
echo [3/7] WebView2 文件目录检查 >> "%REPORT%"
echo -------------------------------------------- >> "%REPORT%"

set "WV2_SYS=%ProgramFiles(x86)%\Microsoft\EdgeWebView"
set "WV2_SYS64=%ProgramFiles%\Microsoft\EdgeWebView"
if defined ProgramW6432 set "WV2_SYS64=%ProgramW6432%\Microsoft\EdgeWebView"
set "WV2_USER=%LOCALAPPDATA%\Microsoft\EdgeWebView"

echo "系统级目录一: %WV2_SYS%" >> "%REPORT%"
if exist "%WV2_SYS%" (
    echo   [存在] >> "%REPORT%"
    dir /b "%WV2_SYS%" >> "%REPORT%" 2>nul
) else (
    echo   [不存在] >> "%REPORT%"
)
echo. >> "%REPORT%"

echo "系统级目录二: %WV2_SYS64%" >> "%REPORT%"
if exist "%WV2_SYS64%" (
    echo   [存在] >> "%REPORT%"
    dir /b "%WV2_SYS64%" >> "%REPORT%" 2>nul
) else (
    echo   [不存在] >> "%REPORT%"
)
echo. >> "%REPORT%"

echo "用户级: %WV2_USER%" >> "%REPORT%"
if exist "%WV2_USER%" (
    echo   [存在] >> "%REPORT%"
    dir /b "%WV2_USER%" >> "%REPORT%" 2>nul
) else (
    echo   [不存在] >> "%REPORT%"
)
echo. >> "%REPORT%"

rem ========== 3b. WebView2 PE architecture ==========
echo [3b/7] 正在检查 WebView2 x64 实体组件...
echo [3b/7] WebView2 x64 实体组件检查（pv存在不等于x64可用） >> "%REPORT%"
echo -------------------------------------------- >> "%REPORT%"

powershell -NoProfile -Command "$found64=$false; $found86=$false; foreach($r in @($env:WV2_SYS,$env:WV2_SYS64,$env:WV2_USER)){ $a=Join-Path $r 'Application'; if(Test-Path -LiteralPath $a){ foreach($v in Get-ChildItem -LiteralPath $a -Directory -ErrorAction SilentlyContinue){ foreach($p in @((Join-Path $v.FullName 'msedgewebview2.exe'),(Join-Path $v.FullName 'EBWebView\x64\msedgewebview2.exe'))){ if(Test-Path -LiteralPath $p){ $fs=$null; try{ $fs=[IO.File]::OpenRead($p); $br=New-Object IO.BinaryReader($fs); if($fs.Length -lt 64 -or $br.ReadUInt16() -ne 0x5A4D){ throw 'MZ' }; $fs.Position=0x3C; $pe=$br.ReadInt32(); if($pe -lt 0 -or $pe -gt $fs.Length-6){ throw 'offset' }; $fs.Position=$pe; if($br.ReadUInt32() -ne 0x4550){ throw 'PE' }; $m=$br.ReadUInt16(); if($m -eq 0x8664){ $tag='[检测到 x64 组件]'; $found64=$true } elseif($m -eq 0x014C){ $tag='[检测到 x86 组件]'; $found86=$true } else { $tag='[未知架构]' } } catch { $tag='[未知/读取失败]' } finally { if($null -ne $fs){ $fs.Dispose() } }; Write-Output ($tag+' '+$p) } } } } }; if($found64){ exit 0 } elseif($found86){ exit 2 } else { exit 1 }" >> "%REPORT%" 2>nul
set "WV2_ARCH_RESULT=%errorlevel%"
if "%WV2_ARCH_RESULT%"=="0" (
    echo   [已确认 x64 组件文件] >> "%REPORT%"
) else if "%WV2_ARCH_RESULT%"=="2" (
    echo   [检测到 x86 组件，尚未确认 x64] >> "%REPORT%"
) else (
    echo   [未能确认 x64 组件，不代表没有安装] >> "%REPORT%"
)
echo. >> "%REPORT%"

:: ========== 4. WebView2 注册表检查 ==========
echo [4/7] 正在检查 WebView2 注册表...
echo [4/7] WebView2 注册表检查 >> "%REPORT%"
echo -------------------------------------------- >> "%REPORT%"

set "REG_GUID={F3017226-FE2A-4295-8BDF-00C3A9A7E4C5}"

set "WV2_PV="
for /f "tokens=3" %%a in ('reg query "HKLM\SOFTWARE\WOW6432Node\Microsoft\EdgeUpdate\Clients\%REG_GUID%" /v pv 2^>nul ^| findstr /i "pv"') do set "WV2_PV=%%a"
if not defined WV2_PV (
    for /f "tokens=3" %%a in ('reg query "HKCU\SOFTWARE\Microsoft\EdgeUpdate\Clients\%REG_GUID%" /v pv 2^>nul ^| findstr /i "pv"') do set "WV2_PV=%%a"
)

echo --- HKLM (系统级) --- >> "%REPORT%"
reg query "HKLM\SOFTWARE\WOW6432Node\Microsoft\EdgeUpdate\Clients\%REG_GUID%" /v pv >> "%REPORT%" 2>nul
if errorlevel 1 (
    echo   [未找到] >> "%REPORT%"
)
echo. >> "%REPORT%"

echo --- HKCU (当前用户) --- >> "%REPORT%"
reg query "HKCU\SOFTWARE\Microsoft\EdgeUpdate\Clients\%REG_GUID%" /v pv >> "%REPORT%" 2>nul
if errorlevel 1 (
    echo   [未找到] >> "%REPORT%"
)
echo. >> "%REPORT%"

echo --- HKLM 安装路径 --- >> "%REPORT%"
reg query "HKLM\SOFTWARE\WOW6432Node\Microsoft\EdgeUpdate\Clients\%REG_GUID%" /v pv >> "%REPORT%" 2>nul
reg query "HKLM\SOFTWARE\WOW6432Node\Microsoft\EdgeUpdate\Clients\%REG_GUID%" /v ap >> "%REPORT%" 2>nul
echo. >> "%REPORT%"

echo --- HKCU 安装路径 --- >> "%REPORT%"
reg query "HKCU\SOFTWARE\Microsoft\EdgeUpdate\Clients\%REG_GUID%" /v pv >> "%REPORT%" 2>nul
reg query "HKCU\SOFTWARE\Microsoft\EdgeUpdate\Clients\%REG_GUID%" /v ap >> "%REPORT%" 2>nul
echo. >> "%REPORT%"

:: ========== 5. WebView2 进程检查 ==========
echo [5/7] 正在检查 WebView2 进程...
echo [5/7] WebView2 相关进程 >> "%REPORT%"
echo -------------------------------------------- >> "%REPORT%"
tasklist /FI "IMAGENAME eq msedgewebview2.exe" /FO CSV /NH >> "%REPORT%" 2>nul
if errorlevel 1 (
    echo   无 WebView2 进程运行 >> "%REPORT%"
)
echo. >> "%REPORT%"

:: ========== 6. Edge 浏览器检查 ==========
echo [6/7] 正在检查 Edge 浏览器...
echo [6/7] Microsoft Edge 浏览器检查 >> "%REPORT%"
echo -------------------------------------------- >> "%REPORT%"
echo --- Edge 版本 (注册表) --- >> "%REPORT%"
reg query "HKLM\SOFTWARE\Microsoft\Edge\BLBeacon" /v version >> "%REPORT%" 2>nul
if errorlevel 1 (
    reg query "HKCU\SOFTWARE\Microsoft\Edge\BLBeacon" /v version >> "%REPORT%" 2>nul
)
if errorlevel 1 (
    echo   [未找到 Edge 版本信息] >> "%REPORT%"
)
echo. >> "%REPORT%"
echo --- Edge 安装路径 (注册表) --- >> "%REPORT%"
reg query "HKLM\SOFTWARE\Microsoft\Windows\CurrentVersion\App Paths\msedge.exe" /ve >> "%REPORT%" 2>nul
if errorlevel 1 (
    echo   [未找到 Edge 安装路径] >> "%REPORT%"
)
echo. >> "%REPORT%"

:: ========== 7. C盘管家安装信息 ==========
echo [7/7] 正在检查 C盘管家安装信息...
echo [7/7] C盘管家安装信息 >> "%REPORT%"
echo -------------------------------------------- >> "%REPORT%"
echo --- 安装路径 (注册表) --- >> "%REPORT%"
reg query "HKLM\SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall" /s /f "C盘管家" >> "%REPORT%" 2>nul
if errorlevel 1 (
    reg query "HKCU\SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall" /s /f "C盘管家" >> "%REPORT%" 2>nul
)
if errorlevel 1 (
    echo   [注册表中未找到 C盘管家] >> "%REPORT%"
)
echo. >> "%REPORT%"

:: ========== 8. 结论判定（反馈 P 修正后的判据） ==========
echo [8/8] 正在生成结论...
echo [8/8] 结论 >> "%REPORT%"
echo -------------------------------------------- >> "%REPORT%"
if "%WV2_ARCH_RESULT%"=="0" (
    echo   [已检测到] x64 组件文件；这不保证 C盘管家一定能启动。 >> "%REPORT%"
) else if "%WV2_ARCH_RESULT%"=="2" (
    echo   [待确认] 检测到 x86 组件，但未能确认 x64；不代表只装了 32 位。 >> "%REPORT%"
) else (
    echo   [未知] 未能确认 x64 组件；可能未安装、路径未覆盖或文件读取受限。 >> "%REPORT%"
)
if not defined WV2_PV (
    echo   注册表未查到 pv；正常新装会由安装器引导，更新模式可能跳过引导。 >> "%REPORT%"
)
echo   本报告仅检查当前执行账户；换账户提权时不代表原用户的安装环境。 >> "%REPORT%"
echo   已安装 x64 Runtime 时不必反复重装；仍无法启动请核对安装位置和系统策略。 >> "%REPORT%"
echo   微软官方说明：https://developer.microsoft.com/zh-cn/microsoft-edge/webview2/ >> "%REPORT%"
echo. >> "%REPORT%"

echo ============================================ >> "%REPORT%"
echo   诊断完成！                                 >> "%REPORT%"
echo   报告已保存到桌面:                           >> "%REPORT%"
echo   "%REPORT%"                                 >> "%REPORT%"
echo ============================================ >> "%REPORT%"

echo.
echo 诊断完成！报告已生成到桌面：
echo "%REPORT%"
echo.
echo 请将此文件发送给 C盘管家开发者进行分析。
echo.
pause
