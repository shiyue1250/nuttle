; Record 110: the WeChat share entry (sparse package Nuttle.ShareTarget) is registered from inside the app
; against the install folder. Remove it on uninstall so Windows does not keep a share-menu item pointing at a deleted exe.
!macro NSIS_HOOK_PREUNINSTALL
  nsExec::Exec 'powershell -NoProfile -ExecutionPolicy Bypass -WindowStyle Hidden -Command "Get-AppxPackage Nuttle.ShareTarget | Remove-AppxPackage"'
  ; The capture certificate (src-tauri/src/capture/proxy.rs, CA_NAME) would stay trusted after the app is gone; Windows asks to confirm.
  ; Keep it when a newer installer removes this version first: it runs this file in place, a real uninstall runs a copy from the temp folder.
  ; Skip silent mode as well, nobody can answer the dialog there.
  ; ponytail: "uninstall" chosen inside the installer of the same version also runs in place and keeps it; the app's Settings remove it any time.
  ${If} $EXEDIR != $INSTDIR
  ${AndIfNot} ${Silent}
    nsExec::Exec 'certutil -user -delstore Root "Nuttle Local Capture CA"'
  ${EndIf}
!macroend

; Record M008: on a Chinese-UI Windows the shortcuts and the "Apps" entry read 囤囤鼠 instead of Nuttle.
; Task 94: the CN package (service.txt in the install folder, see src-tauri/src/service.rs) reads 囤囤鼠 on any UI language.
; Only display names change; productName, identifier, exe, install dir and the uninstall key name stay.
; Shortcuts are renamed, not recreated, so they keep the AppUserModelID notifications rely on.
; Updates run the installer with /UPDATE, which creates no shortcuts, so a renamed one is never duplicated.
; Names are literal: .onGUIEnd compiles where this file is included, before the template defines PRODUCTNAME / UNINSTKEY.
!macro NUTTLE_ZH_SHORTCUTS
  Push $0
  System::Call 'kernel32::GetUserDefaultUILanguage() i .r0'
  IntOp $0 $0 & 0x3FF
  ${If} $0 = 0x04
  ${OrIf} ${FileExists} "$INSTDIR\service.txt"
    ${If} ${FileExists} "$SMPROGRAMS\Nuttle.lnk"
      Delete "$SMPROGRAMS\囤囤鼠.lnk"
      Rename "$SMPROGRAMS\Nuttle.lnk" "$SMPROGRAMS\囤囤鼠.lnk"
    ${EndIf}
    ${If} ${FileExists} "$DESKTOP\Nuttle.lnk"
      Delete "$DESKTOP\囤囤鼠.lnk"
      Rename "$DESKTOP\Nuttle.lnk" "$DESKTOP\囤囤鼠.lnk"
    ${EndIf}
    WriteRegStr SHCTX "Software\Microsoft\Windows\CurrentVersion\Uninstall\Nuttle" "DisplayName" "囤囤鼠"
  ${EndIf}
  Pop $0
!macroend

!macro NSIS_HOOK_POSTINSTALL
  !insertmacro NUTTLE_ZH_SHORTCUTS
!macroend

; The GUI installer creates the desktop shortcut on the finish page, after POSTINSTALL; rename it once the window closes.
Function .onGUIEnd
  !insertmacro NUTTLE_ZH_SHORTCUTS
FunctionEnd

; Tauri's uninstaller only removes the Nuttle.lnk shortcuts.
!macro NSIS_HOOK_POSTUNINSTALL
  ${If} $UpdateMode <> 1
    Delete "$SMPROGRAMS\囤囤鼠.lnk"
    Delete "$DESKTOP\囤囤鼠.lnk"
  ${EndIf}
!macroend
