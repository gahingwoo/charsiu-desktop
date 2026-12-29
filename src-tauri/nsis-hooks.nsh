; SPDX-License-Identifier: GPL-2.0-only
;
; Included by Tauri's installer.nsi. 0.4.0 and older installed for one account
; (%LOCALAPPDATA%\Charsiu Desktop, an uninstall entry in HKCU); this setup
; installs for the whole computer and takes those copies away. Settings, chats
; and models are in other folders and are not touched.
;
; The accounts whose registry is loaded are done here: the one that installs,
; and whoever else is signed in. The old uninstaller is not run for them: it
; lies where that account can replace it, and this setup is elevated. The
; others are done by the app at its first start there (src/old_copy.rs).

!macro NSIS_HOOK_PREINSTALL
  ; the old copy of the account that installs, still open: ask, or close it with /S
  ReadRegStr $R9 HKCU "${MANUPRODUCTKEY}" ""
  ${If} $R9 != ""
  ${AndIf} $R9 != $INSTDIR
  ${AndIf} ${FileExists} "$R9\${MAINBINARYNAME}.exe"
    !insertmacro CheckIfAppIsRunning "$R9\${MAINBINARYNAME}.exe" "${PRODUCTNAME}"
  ${EndIf}
!macroend

; The account's shortcut in its folder VALUE, unless it starts the new copy.
; Not "when it starts the old one": read from here, a target in another
; account's AppData\Local becomes the same place in this account's.
!macro DeleteOldShortcut VALUE
  ReadRegStr $R6 HKU "$R8\Software\Microsoft\Windows\CurrentVersion\Explorer\User Shell Folders" "${VALUE}"
  StrCpy $0 $R6 13
  ${If} $0 == "%USERPROFILE%" ; the account's, not this setup's
    StrCpy $R6 $R6 "" 13
    ReadRegStr $0 HKLM "SOFTWARE\Microsoft\Windows NT\CurrentVersion\ProfileList\$R8" "ProfileImagePath"
    ExpandEnvStrings $0 $0
    StrCpy $R6 "$0$R6"
  ${EndIf}
  !insertmacro IsShortcutTarget "$R6\${PRODUCTNAME}.lnk" "$INSTDIR\${MAINBINARYNAME}.exe"
  Pop $0
  ${If} $R6 != ""
  ${AndIf} $0 <> 1
    !insertmacro UnpinShortcut "$R6\${PRODUCTNAME}.lnk"
    Delete "$R6\${PRODUCTNAME}.lnk"
  ${EndIf}
!macroend

!macro NSIS_HOOK_POSTINSTALL
  StrCpy $R7 0
  ${Do}
    ; $R8 the account's hive, $R9 the folder of its copy
    EnumRegKey $R8 HKU "" $R7
    ${If} $R8 == ""
      ${ExitDo}
    ${EndIf}
    IntOp $R7 $R7 + 1
    ReadRegStr $R6 HKU "$R8\${UNINSTKEY}" "UninstallString"
    ReadRegStr $R9 HKU "$R8\${MANUPRODUCTKEY}" ""
    ${If} $R6 != ""
    ${AndIf} $R9 != ""
    ${AndIf} $R9 != $INSTDIR
      Delete "$R9\${MAINBINARYNAME}.exe"
      ; open in another account: left to its first start there
      ${IfNot} ${FileExists} "$R9\${MAINBINARYNAME}.exe"
        !insertmacro DeleteOldShortcut "Programs"
        !insertmacro DeleteOldShortcut "Desktop"
        Delete "$R9\uninstall.exe"
        RMDir "$R9"
        DeleteRegKey HKU "$R8\${UNINSTKEY}"
        DeleteRegKey HKU "$R8\${MANUPRODUCTKEY}"
        DeleteRegKey /ifempty HKU "$R8\${MANUKEY}"
      ${EndIf}
    ${EndIf}
  ${Loop}
!macroend
