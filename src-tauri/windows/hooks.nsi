; C盘管家 NSIS 安装钩子：OS 版本预检 + WebView2 x64 预检 + 注册/注销后台扫描服务（DiskButlerScanSvc）。
; 安装器以 perMachine 模式运行（已提权），此处无需再次 UAC。

!include WinVer.nsh

!macro WV2_ARCH UN WV2P OUT
  StrCpy ${OUT} "unknown"
  ; NSIS 文件读取成功不会清除先前的错误标志。
  ClearErrors
  FileOpen $8 "${WV2P}" r
  IfErrors wv2pe_done_${UN}
  FileReadByte $8 $7
  FileReadByte $8 $9
  IfErrors wv2pe_close_${UN}
  IntOp $9 $9 << 8
  IntOp $7 $7 + $9
  IntCmp $7 0x5A4D 0 wv2pe_close_${UN} wv2pe_close_${UN}
  ClearErrors
  FileSeek $8 0x3C SET
  IfErrors wv2pe_close_${UN}
  FileReadByte $8 $7
  FileReadByte $8 $9
  IntOp $9 $9 << 8
  IntOp $7 $7 + $9
  FileReadByte $8 $9
  IntOp $9 $9 << 16
  IntOp $7 $7 + $9
  FileReadByte $8 $9
  IfErrors wv2pe_close_${UN}
  IntOp $9 $9 << 24
  IntOp $7 $7 + $9
  ClearErrors
  FileSeek $8 $7 SET
  IfErrors wv2pe_close_${UN}
  FileReadByte $8 $7
  FileReadByte $8 $9
  IfErrors wv2pe_close_${UN}
  IntOp $9 $9 << 8
  IntOp $7 $7 + $9
  IntCmp $7 0x4550 0 wv2pe_close_${UN} wv2pe_close_${UN}
  FileReadByte $8 $7
  FileReadByte $8 $9
  IfErrors wv2pe_close_${UN}
  IntCmp $7 0 0 wv2pe_close_${UN} wv2pe_close_${UN}
  IntCmp $9 0 0 wv2pe_close_${UN} wv2pe_close_${UN}
  FileReadByte $8 $7
  FileReadByte $8 $9
  IfErrors wv2pe_close_${UN}
  IntOp $9 $9 << 8
  IntOp $7 $7 + $9
  IntCmp $7 0x8664 wv2pe_x64_${UN}
  IntCmp $7 0x014C wv2pe_x86_${UN} wv2pe_close_${UN} wv2pe_close_${UN}
  wv2pe_x64_${UN}:
    StrCpy ${OUT} "x64"
    Goto wv2pe_close_${UN}
  wv2pe_x86_${UN}:
    StrCpy ${OUT} "x86"
  wv2pe_close_${UN}:
    FileClose $8
  wv2pe_done_${UN}:
    ClearErrors
!macroend

!macro WV2_SCAN UN ROOT
  StrCmp $3 "x64" wv2scan_done_${UN}
  ClearErrors
  FindFirst $5 $6 "${ROOT}\*"
  IfErrors wv2scan_done_${UN}
  wv2scan_loop_${UN}:
    StrCmp $6 "" wv2scan_close_${UN}
    StrCmp $6 "." wv2scan_next_${UN}
    StrCmp $6 ".." wv2scan_next_${UN}
    IfFileExists "${ROOT}\$6\msedgewebview2.exe" 0 wv2scan_legacy_${UN}
    !insertmacro WV2_ARCH ${UN}_FLAT "${ROOT}\$6\msedgewebview2.exe" $R9
    StrCmp $R9 "x64" wv2scan_x64_${UN}
    StrCmp $R9 "x86" 0 wv2scan_legacy_${UN}
    StrCpy $3 "x86"
  wv2scan_legacy_${UN}:
    IfFileExists "${ROOT}\$6\EBWebView\x64\msedgewebview2.exe" 0 wv2scan_next_${UN}
    !insertmacro WV2_ARCH ${UN}_LEGACY "${ROOT}\$6\EBWebView\x64\msedgewebview2.exe" $R9
    StrCmp $R9 "x64" wv2scan_x64_${UN}
    StrCmp $R9 "x86" 0 wv2scan_next_${UN}
    StrCpy $3 "x86"
  wv2scan_next_${UN}:
    ClearErrors
    FindNext $5 $6
    IfErrors wv2scan_close_${UN}
    Goto wv2scan_loop_${UN}
  wv2scan_x64_${UN}:
    StrCpy $3 "x64"
  wv2scan_close_${UN}:
    FindClose $5
  wv2scan_done_${UN}:
    ClearErrors
!macroend

!macro NSIS_HOOK_PREINSTALL
  ; OS 版本预检：本软件需要 Windows 10 及以上（WebView2 与 Rust 工具链均不支持 Win7/8），
  ; 老系统上给人话提示后中止，而不是装完打不开让用户瞎猜
  ${IfNot} ${AtLeastWin10}
    MessageBox MB_ICONSTOP "很抱歉，本软件需要 Windows 10 或 Windows 11（64 位）系统。$\r$\n$\r$\n您的系统版本较低，无法运行本软件，安装已取消。"
    Abort
  ${EndIf}

  ClearErrors
  StrCpy $2 ""
  ReadRegStr $1 HKLM "SOFTWARE\WOW6432Node\Microsoft\EdgeUpdate\Clients\{F3017226-FE2A-4295-8BDF-00C3A9A7E4C5}" "pv"
  StrCmp $1 "" 0 wv2_pv_ok
  ClearErrors
  ReadRegStr $2 HKCU "SOFTWARE\Microsoft\EdgeUpdate\Clients\{F3017226-FE2A-4295-8BDF-00C3A9A7E4C5}" "pv"
  StrCmp $2 "" wv2_check_done
  wv2_pv_ok:
    StrCpy $3 "unknown"
    !insertmacro WV2_SCAN SYS32 "$PROGRAMFILES32\Microsoft\EdgeWebView\Application"
    !insertmacro WV2_SCAN SYS64 "$PROGRAMFILES64\Microsoft\EdgeWebView\Application"
    SetShellVarContext current
    !insertmacro WV2_SCAN USER "$LOCALAPPDATA\Microsoft\EdgeWebView\Application"
    SetShellVarContext all
    StrCmp $3 "x64" wv2_check_done
    StrCmp $3 "x86" wv2_warn_x86 wv2_warn_unknown
  wv2_warn_x86:
    StrCpy $R7 "检测到 32 位 WebView2 组件，但尚未确认 64 位组件。"
    Goto wv2_show_warning
  wv2_warn_unknown:
    StrCpy $R7 "暂时未能确认 64 位 WebView2 组件，不代表你的电脑没有安装。"
  wv2_show_warning:
    MessageBox MB_ICONEXCLAMATION|MB_YESNO "$R7$\r$\n本软件需要 64 位组件。$\r$\n$\r$\n如果你已安装 x64 Runtime，可点“否”继续安装后尝试启动，不需要反复重装。$\r$\n若仍无法打开，请核对组件安装位置；单位策略限制请联系管理员。$\r$\n$\r$\n是否现在打开微软官方说明页面？" IDYES wv2_open_dl
    Goto wv2_check_done
  wv2_open_dl:
    ExecShell "open" "https://developer.microsoft.com/zh-cn/microsoft-edge/webview2/"
    Abort
  wv2_check_done:
    ClearErrors

  ; 覆盖安装前先停止旧服务，避免 exe 被进程锁定导致写入失败
  nsExec::ExecToLog 'sc.exe stop DiskButlerScanSvc'
  Pop $0
  Sleep 1500
!macroend

!macro NSIS_HOOK_POSTINSTALL
  ; 创建并启动只读 MFT 扫描服务；失败不阻塞安装（主程序会自动回退慢速扫描）
  nsExec::ExecToLog '"$INSTDIR\disk-butler-svc.exe" install'
  Pop $0
!macroend

!macro NSIS_HOOK_PREUNINSTALL
  ; 停止并删除服务，保证卸载干净、不留后台进程
  nsExec::ExecToLog '"$INSTDIR\disk-butler-svc.exe" uninstall'
  Pop $0
!macroend
