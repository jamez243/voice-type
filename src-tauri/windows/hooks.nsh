; Early versions were called VoiceTyper and had no installer. Replace such a
; copy, so that two never run. Its settings stay where they are and are used.
!macro NSIS_HOOK_PREINSTALL
  ${If} ${FileExists} "$LOCALAPPDATA\Programs\VoiceTyper\VoiceTyper.exe"
    nsExec::Exec 'taskkill /F /IM VoiceTyper.exe'
    Pop $0
    Sleep 500
    RMDir /r "$LOCALAPPDATA\Programs\VoiceTyper"
    Delete "$SMPROGRAMS\VoiceTyper.lnk"
    Delete "$SMPROGRAMS\Voice Typer.lnk"
    Delete "$DESKTOP\Voice Typer.lnk"
  ${EndIf}
!macroend

; Ask a new user about starting at sign-in. A silent or passive install does
; not ask and leaves it off. It can be changed in Settings.
!macro NSIS_HOOK_POSTINSTALL
  ${IfNot} ${FileExists} "$APPDATA\VoiceTyper\config.json"
  ${AndIf} $PassiveMode <> 1
    MessageBox MB_YESNO|MB_ICONQUESTION "Start Voice Type when you sign in to Windows?" /SD IDNO IDNO +2
    ExecWait '"$INSTDIR\${MAINBINARYNAME}.exe" --start-at-sign-in'
  ${EndIf}
!macroend

; The settings folder kept its first name, so Tauri's own cleanup misses it.
!macro NSIS_HOOK_POSTUNINSTALL
  ${If} $UpdateMode <> 1
    DeleteRegValue HKCU "Software\Microsoft\Windows\CurrentVersion\Run" "VoiceTyper"
    ${If} $DeleteAppDataCheckboxState = 1
      RMDir /r "$APPDATA\VoiceTyper"
      RMDir /r "$LOCALAPPDATA\VoiceTyper"
    ${EndIf}
  ${EndIf}
!macroend