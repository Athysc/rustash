; Rustash NSIS installer hooks (plan §11): put the install folder, which holds
; rustash.exe (the CLI), on the *user* PATH, and take it off again on
; uninstall. Per-user install (no admin), so only HKCU is touched.
;
; Safety: NSIS strings are limited to NSIS_MAX_STRLEN (1024 in the stock
; build). A longer PATH would be truncated when read, so it is left alone and
; the user is told to add the folder by hand (docs/user-guide.md).

!include "WinMessages.nsh"

!define RUSTASH_PATH_MAX 1000

Function RustashPathAdd
  ReadRegStr $0 HKCU "Environment" "Path"
  StrLen $4 $0
  IntCmp $4 ${RUSTASH_PATH_MAX} toolong 0 toolong
  ; Already there? Look for "<INSTDIR>;" at the start or after a ";".
  StrCpy $1 "$0;"
  StrLen $3 "$INSTDIR;"
  StrLen $4 $1
  StrCpy $2 0
  search:
    IntCmp $2 $4 notfound 0 notfound
    StrCpy $5 $1 $3 $2
    StrCmp $5 "$INSTDIR;" 0 next
    IntCmp $2 0 done
    IntOp $6 $2 - 1
    StrCpy $7 $1 1 $6
    StrCmp $7 ";" done next
  next:
    IntOp $2 $2 + 1
    Goto search
  notfound:
    StrCmp $0 "" 0 append
    WriteRegExpandStr HKCU "Environment" "Path" "$INSTDIR"
    Goto broadcast
  append:
    WriteRegExpandStr HKCU "Environment" "Path" "$0;$INSTDIR"
  broadcast:
    SendMessage ${HWND_BROADCAST} ${WM_SETTINGCHANGE} 0 "STR:Environment" /TIMEOUT=5000
    DetailPrint "Added $INSTDIR to your PATH (open a new terminal to use 'rustash')."
    Goto done
  toolong:
    DetailPrint "Your PATH is too long to edit safely; add $INSTDIR to it yourself to use 'rustash' in a terminal."
  done:
FunctionEnd

Function un.RustashPathRemove
  ReadRegStr $0 HKCU "Environment" "Path"
  StrLen $1 $0
  IntCmp $1 ${RUSTASH_PATH_MAX} done 0 done
  StrCpy $2 ""
  StrCpy $3 "$0;"
  loop:
    StrCmp $3 "" finish
    StrCpy $4 0
  findsep:
    StrCpy $5 $3 1 $4
    StrCmp $5 ";" gotsep
    IntOp $4 $4 + 1
    Goto findsep
  gotsep:
    StrCpy $6 $3 $4
    IntOp $4 $4 + 1
    StrCpy $3 $3 "" $4
    StrCmp $6 "" loop
    StrCmp $6 "$INSTDIR" loop
    StrCmp $2 "" 0 join
    StrCpy $2 $6
    Goto loop
  join:
    StrCpy $2 "$2;$6"
    Goto loop
  finish:
    StrCmp $2 $0 done
    WriteRegExpandStr HKCU "Environment" "Path" $2
    SendMessage ${HWND_BROADCAST} ${WM_SETTINGCHANGE} 0 "STR:Environment" /TIMEOUT=5000
  done:
FunctionEnd

!macro NSIS_HOOK_POSTINSTALL
  Call RustashPathAdd
!macroend

!macro NSIS_HOOK_POSTUNINSTALL
  Call un.RustashPathRemove
!macroend
