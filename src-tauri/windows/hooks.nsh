; ${MAINBINARYNAME} comes from Tauri's installer template (the Cargo binary name, not the
; product name). Never hard-code the .exe name here.
!macro NSIS_HOOK_POSTINSTALL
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

  ; Best-effort inbound firewall rule (succeeds when elevated; ignored otherwise)
  nsExec::ExecToLog 'netsh advfirewall firewall add rule name="QuickShare+" dir=in action=allow program="$INSTDIR\${MAINBINARYNAME}.exe" enable=yes profile=private,domain'
!macroend

!macro NSIS_HOOK_POSTUNINSTALL
  Delete "$SENDTO\QuickShare+.lnk"
  DeleteRegKey HKCU "Software\Classes\*\shell\QuickShare+"
  DeleteRegKey HKCU "Software\Classes\Directory\shell\QuickShare+"
  DeleteRegKey HKCU "Software\Classes\quickshareplus"

  ; Best-effort cleanup of inbound firewall rule
  nsExec::ExecToLog 'netsh advfirewall firewall delete rule name="QuickShare+" program="$INSTDIR\${MAINBINARYNAME}.exe"'
!macroend
