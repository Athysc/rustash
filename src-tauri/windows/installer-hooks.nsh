; Rustash NSIS installer hooks (plan §11): put the install folder, which holds
; rustash.exe (the CLI), on the *user* PATH, and take it off again on
; uninstall. Per-user install (no admin), so only HKCU is touched.
;
; Safety: NSIS strings hold at most NSIS_MAX_STRLEN characters (1024 in the
; stock build). ReadRegStr does not truncate a longer value: it returns an
; EMPTY string with the error flag set, exactly as for a missing value. Writing
; after such a read would replace the user's whole PATH with the install
; folder, so:
;   - a value that exists but cannot be read is never written (the user is
;     told to add the folder by hand, docs/user-guide.md);
;   - the value is only created when it really does not exist;
;   - nothing is appended if the result would not fit in an NSIS string;
;   - the uninstaller writes only when it read the value and found the entry.

!include "WinMessages.nsh"

; Sets $8 to 1 if HKCU\Environment has a value named Path (any type, any
; length), else 0. Uses $7 and $9.
Function RustashPathValueExists
  StrCpy $8 0
  StrCpy $9 0
  loop:
    ClearErrors
    EnumRegValue $7 HKCU "Environment" $9
    IfErrors done
    StrCmp $7 "" done
    StrCmp $7 "Path" found ; StrCmp ignores case
    IntOp $9 $9 + 1
    Goto loop
  found:
    StrCpy $8 1
  done:
FunctionEnd

Function RustashPathAdd
  ClearErrors
  ReadRegStr $0 HKCU "Environment" "Path"
  IfErrors 0 readok
    Call RustashPathValueExists
    StrCmp $8 1 unreadable
    ; No PATH value yet: create it with just the install folder.
    WriteRegExpandStr HKCU "Environment" "Path" "$INSTDIR"
    Goto broadcast
  readok:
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
    ; "$0;$INSTDIR" plus the terminating NUL must fit in an NSIS string,
    ; or it would be cut off when built.
    StrLen $4 $0
    StrLen $5 "$INSTDIR"
    IntOp $4 $4 + $5
    IntOp $4 $4 + 2
    IntCmp $4 ${NSIS_MAX_STRLEN} 0 0 toolong
    WriteRegExpandStr HKCU "Environment" "Path" "$0;$INSTDIR"
  broadcast:
    SendMessage ${HWND_BROADCAST} ${WM_SETTINGCHANGE} 0 "STR:Environment" /TIMEOUT=5000
    DetailPrint "Added $INSTDIR to your PATH (open a new terminal to use 'rustash')."
    Goto done
  unreadable:
  toolong:
    DetailPrint "Your PATH is too long to edit safely, so it was left unchanged; add $INSTDIR to it yourself to use 'rustash' in a terminal."
  done:
FunctionEnd

Function un.RustashPathRemove
  ClearErrors
  ReadRegStr $0 HKCU "Environment" "Path"
  ; Missing, or too long for NSIS to read: never write it.
  IfErrors done
  StrCpy $2 ""
  StrCpy $3 "$0;"
  StrCpy $8 0 ; set to 1 when the install folder is found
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
    StrCmp $6 "$INSTDIR" 0 keep
    StrCpy $8 1
    Goto loop
  keep:
    StrCmp $2 "" 0 join
    StrCpy $2 $6
    Goto loop
  join:
    StrCpy $2 "$2;$6"
    Goto loop
  finish:
    ; Not ours to change unless the install folder was on it.
    StrCmp $8 1 0 done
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
