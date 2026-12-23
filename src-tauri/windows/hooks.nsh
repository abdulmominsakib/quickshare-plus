; ${MAINBINARYNAME} comes from Tauri's installer template (the Cargo binary name, not the
; product name). Never hard-code the .exe name here.
!define QSP_HOOKS_DIR "${__FILEDIR__}"

!macro NSIS_HOOK_PREINSTALL
  ; Windows may still have the context menu library loaded, which blocks overwriting it but not
  ; renaming it. The copy goes away now or with the next update.
  Delete "$INSTDIR\quickshare_plus_menu.old"
  Rename "$INSTDIR\quickshare_plus_menu.dll" "$INSTDIR\quickshare_plus_menu.old"
  Delete "$INSTDIR\quickshare_plus_menu.old"
!macroend

!macro NSIS_HOOK_POSTINSTALL
  ; Built by beforeBuildCommand. Not in "resources", which must exist for every cargo command.
  File "/oname=quickshare_plus_menu.dll" "${QSP_HOOKS_DIR}\..\..\target\release\quickshare_plus_menu.dll"

  ; Add Explorer "Send to -> QuickShare+" shortcut
  CreateShortCut "$SENDTO\QuickShare+.lnk" "$INSTDIR\${MAINBINARYNAME}.exe"

  ; Per-user Explorer right-click context menu for files and folders
  WriteRegStr HKCU "Software\Classes\*\shell\QuickShare+" "" "Send with QuickShare+"
  WriteRegStr HKCU "Software\Classes\*\shell\QuickShare+" "Icon" '"$INSTDIR\${MAINBINARYNAME}.exe"'
  WriteRegStr HKCU "Software\Classes\*\shell\QuickShare+\command" "" '"$INSTDIR\${MAINBINARYNAME}.exe" "%1"'

  WriteRegStr HKCU "Software\Classes\Directory\shell\QuickShare+" "" "Send with QuickShare+"
  WriteRegStr HKCU "Software\Classes\Directory\shell\QuickShare+" "Icon" '"$INSTDIR\${MAINBINARYNAME}.exe"'
  WriteRegStr HKCU "Software\Classes\Directory\shell\QuickShare+\command" "" '"$INSTDIR\${MAINBINARYNAME}.exe" "%1"'

  ; Register quickshareplus:// custom protocol
  WriteRegStr HKCU "Software\Classes\quickshareplus" "" "URL:QuickShare+ Protocol"
  WriteRegStr HKCU "Software\Classes\quickshareplus" "URL Protocol" ""
  WriteRegStr HKCU "Software\Classes\quickshareplus\shell\open\command" "" '"$INSTDIR\${MAINBINARYNAME}.exe" "%1"'

  ; Windows 11 context menu, "Share with" menu and share sheet. Windows only accepts a package
  ; that is signed, or any package while Developer Mode is on, so this does nothing on most PCs
  ; until we sign it.
  ; Sysnative: this installer is 32-bit, and would get the 32-bit PowerShell otherwise.
  nsExec::ExecToLog `"$WINDIR\Sysnative\WindowsPowerShell\v1.0\powershell.exe" -NoProfile -ExecutionPolicy Bypass -Command "Add-AppxPackage -Register -Path '$INSTDIR\share-target\AppxManifest.xml' -ExternalLocation '$INSTDIR'"`
  Pop $0
  ${If} $0 == 0
    ; The package has its own menu entry: don't show the one above as a duplicate.
    DeleteRegKey HKCU "Software\Classes\*\shell\QuickShare+"
    DeleteRegKey HKCU "Software\Classes\Directory\shell\QuickShare+"
  ${EndIf}

  ; Best-effort inbound firewall rule (succeeds when elevated; ignored otherwise)
  nsExec::ExecToLog 'netsh advfirewall firewall add rule name="QuickShare+" dir=in action=allow program="$INSTDIR\${MAINBINARYNAME}.exe" enable=yes profile=private,domain'
!macroend

!macro NSIS_HOOK_PREUNINSTALL
  ; First, so that Windows lets go of the context menu library.
  nsExec::ExecToLog `"$WINDIR\Sysnative\WindowsPowerShell\v1.0\powershell.exe" -NoProfile -ExecutionPolicy Bypass -Command "Get-AppxPackage momin.pro.QuickShare.ShareTarget | Remove-AppxPackage"`
  Pop $0
  Delete "$INSTDIR\quickshare_plus_menu.dll"
  Delete "$INSTDIR\quickshare_plus_menu.old"
!macroend

!macro NSIS_HOOK_POSTUNINSTALL
  Delete "$SENDTO\QuickShare+.lnk"
  DeleteRegKey HKCU "Software\Classes\*\shell\QuickShare+"
  DeleteRegKey HKCU "Software\Classes\Directory\shell\QuickShare+"
  DeleteRegKey HKCU "Software\Classes\quickshareplus"

  ; Best-effort cleanup of inbound firewall rule
  nsExec::ExecToLog 'netsh advfirewall firewall delete rule name="QuickShare+" program="$INSTDIR\${MAINBINARYNAME}.exe"'
!macroend
