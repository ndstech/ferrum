; FER-474 (IDX-S1): FerrumIndexer service in the NSIS installer (Tauri `installerHooks`).
;
; The installer is per-machine (elevated), so these hooks run as an administrator.
; Security rules (review M1/I1, 2026-10-08):
; - Stop and delete of the service use Windows' own tools from System32 (net.exe stop, sc.exe
;   delete), never an executable from the install folder: an old copy there could have been
;   replaced if the folder was user-writable.
; - ferrum-indexer.exe is executed (install, purge) only when $INSTDIR is under Program Files
;   and contains no "\..": elsewhere the folder may be writable by users, and whatever sits there
;   would run elevated. Outside Program Files the service is not installed and Ferrum's
;   Settings > Indexer says why.
; - The mode is applied only when no valid config exists yet (`install --mode-if-new`), also for
;   `/INDEXERMODE=high_performance|shared`. Silent/passive installs default to `shared`.
; - The exe is replaced only once the old service process has let go of it: NSIS skips a locked
;   file without an error in a silent install, and the old version would stay.
; - A failing service step never aborts the Ferrum install.
; The "Delete the application data" checkbox of the uninstaller also removes the indexer files
; in C:\ProgramData\Ferrum.

; $R9 = 1 when $INSTDIR is under Program Files (64 or 32) and has no "\..", else 0.
!macro FER474_INSTDIR_OK
  Push $R8
  Push $R7
  StrCpy $R9 0
  StrLen $R7 "$PROGRAMFILES64\"
  StrCpy $R8 "$INSTDIR" $R7
  ${If} $R8 == "$PROGRAMFILES64\"
    StrCpy $R9 1
  ${EndIf}
  StrLen $R7 "$PROGRAMFILES\"
  StrCpy $R8 "$INSTDIR" $R7
  ${If} $R8 == "$PROGRAMFILES\"
    StrCpy $R9 1
  ${EndIf}
  ; Reject any "\.." segment.
  StrCpy $R7 0
  ${Do}
    StrCpy $R8 "$INSTDIR" 3 $R7
    ${If} $R8 == ""
      ${Break}
    ${EndIf}
    ${If} $R8 == "\.."
      StrCpy $R9 0
      ${Break}
    ${EndIf}
    IntOp $R7 $R7 + 1
  ${Loop}
  Pop $R7
  Pop $R8
!macroend

; Stop the service with System32's net.exe (waits until stopped; no-op if absent).
!macro FER474_STOP_SERVICE
  DetailPrint "FerrumIndexer: stopping service"
  nsExec::Exec '"$SYSDIR\net.exe" stop FerrumIndexer'
  Pop $0
!macroend

; Wait until ferrum-indexer.exe can be replaced: `net stop` gives up while the service is still
; saving its indexes (minutes on a large disk). After 180 s the locked exe is moved aside (Windows
; allows renaming a running exe) so the new one can be installed. MOVE = 0 (uninstall): only wait,
; the exe is still needed to purge its data.
!macro FER474_WAIT_UNLOCKED MOVE
  Push $0
  Push $1
  ${If} ${FileExists} "$INSTDIR\ferrum-indexer.exe"
    StrCpy $1 0
    ${Do}
      ClearErrors
      FileOpen $0 "$INSTDIR\ferrum-indexer.exe" a
      ${IfNot} ${Errors}
        FileClose $0
        ${Break}
      ${EndIf}
      ${If} $1 = 0
        DetailPrint "FerrumIndexer: waiting for the service to finish"
      ${EndIf}
      ${If} $1 >= 180
        !if ${MOVE} = 1
          DetailPrint "FerrumIndexer: still in use, moving the old file aside"
          GetTempFileName $0 "$INSTDIR"
          Delete $0
          ClearErrors
          Rename "$INSTDIR\ferrum-indexer.exe" $0
          ${If} ${Errors}
            DetailPrint "FerrumIndexer: the old file could not be moved; the old version stays"
          ${Else}
            Delete /REBOOTOK $0
          ${EndIf}
        !else
          DetailPrint "FerrumIndexer: still in use"
        !endif
        ${Break}
      ${EndIf}
      Sleep 1000
      IntOp $1 $1 + 1
    ${Loop}
  ${EndIf}
  ClearErrors
  Pop $1
  Pop $0
!macroend

!macro NSIS_HOOK_PREINSTALL
  ; Upgrade/reinstall over a running service: release ferrum-indexer.exe before files are copied.
  !insertmacro FER474_STOP_SERVICE
  !insertmacro FER474_WAIT_UNLOCKED 1
!macroend

!macro NSIS_HOOK_POSTINSTALL
  Push $0
  Push $1
  Push $2
  Push $R9
  !insertmacro FER474_INSTDIR_OK
  ${If} $R9 <> 1
    DetailPrint "FerrumIndexer: not installed, $INSTDIR is outside Program Files."
  ${Else}
    StrCpy $2 ""
    ; Explicit choice on the command line (validated again by the exe); applied only when no
    ; valid config exists yet, like the dialog.
    ClearErrors
    ${GetOptions} $CMDLINE "/INDEXERMODE=" $1
    ${If} $1 == "high_performance"
      StrCpy $2 "install --mode-if-new high_performance"
    ${ElseIf} $1 == "shared"
      StrCpy $2 "install --mode-if-new shared"
    ${Else}
      ; Ask only for a fresh configuration.
      nsExec::Exec '"$INSTDIR\ferrum-indexer.exe" has-config'
      Pop $0
      ${If} $0 == "0"
        StrCpy $2 "install"
      ${ElseIf} ${Silent}
      ${OrIf} $PassiveMode = 1
        StrCpy $2 "install --mode-if-new shared"
      ${Else}
        MessageBox MB_YESNO|MB_ICONQUESTION "Ferrum Indexer$\r$\n$\r$\nIs this PC used only by you?$\r$\n$\r$\nYes = High performance (recommended for a personal PC): all files are indexed without per-user filtering, including file names in other accounts.$\r$\n$\r$\nNo = Shared: results are filtered by each user's access rights, and other users' profiles are not indexed.$\r$\n$\r$\nYou can change this later in Ferrum > Settings > Indexer." /SD IDNO IDYES fer474_hp
        StrCpy $2 "install --mode-if-new shared"
        Goto fer474_run
        fer474_hp:
        StrCpy $2 "install --mode-if-new high_performance"
      ${EndIf}
    ${EndIf}

    fer474_run:
    DetailPrint "FerrumIndexer: $2"
    nsExec::ExecToLog '"$INSTDIR\ferrum-indexer.exe" $2'
    Pop $0
    ${If} $0 != "0"
      DetailPrint "FerrumIndexer: service setup failed (exit $0). Ferrum works without it."
    ${EndIf}
  ${EndIf}
  Pop $R9
  Pop $2
  Pop $1
  Pop $0
!macroend

; FER-604: give folders back to Explorer when Ferrum is uninstalled (Settings > "Use Ferrum as the
; default file manager" writes these keys under each user's HKCU; see
; src-tauri/src/shell_integration/registry.rs). Registry only, nothing is executed.
; The uninstaller runs elevated, possibly as another (admin) account, so every hive loaded under
; HKU is checked (the accounts that are signed in), not only HKCU. A user who was not signed in
; keeps the setting; the recovery is in docs/design/fer604-default-file-manager.md.
; The default verb is reset only while it is still ours; the value it had before is restored from
; <hive>\Software\Ferrum\ShellIntegration\Prev<Class>.
!macro FER604_RESTORE_CLASS HIVE CLASS
  ReadRegStr $R6 HKU "${HIVE}\Software\Classes\${CLASS}\shell" ""
  ${If} $R6 == "Ferrum.Open"
    ReadRegStr $R7 HKU "${HIVE}\Software\Ferrum\ShellIntegration" "Prev${CLASS}"
    ${If} $R7 == ""
    ${OrIf} $R7 == "Ferrum.Open"
      DeleteRegValue HKU "${HIVE}\Software\Classes\${CLASS}\shell" ""
    ${Else}
      WriteRegStr HKU "${HIVE}\Software\Classes\${CLASS}\shell" "" $R7
    ${EndIf}
  ${EndIf}
  DeleteRegKey HKU "${HIVE}\Software\Classes\${CLASS}\shell\Ferrum.Open"
  DeleteRegValue HKU "${HIVE}\Software\Ferrum\ShellIntegration" "Prev${CLASS}"
!macroend

!macro FER604_RESTORE_EXPLORER
  Push $R4
  Push $R5
  Push $R6
  Push $R7
  DetailPrint "Ferrum: folders open in Explorer again"
  StrCpy $R4 0
  ${Do}
    EnumRegKey $R5 HKU "" $R4
    ${If} $R5 == ""
      ${Break}
    ${EndIf}
    IntOp $R4 $R4 + 1
    ; HKU\<SID>_Classes is the same data seen through the merged view: skip it.
    StrCpy $R6 $R5 "" -8
    ${If} $R6 != "_Classes"
      !insertmacro FER604_RESTORE_CLASS "$R5" "Directory"
      !insertmacro FER604_RESTORE_CLASS "$R5" "Drive"
      DeleteRegKey /ifempty HKU "$R5\Software\Ferrum\ShellIntegration"
    ${EndIf}
  ${Loop}
  ; SHCNE_ASSOCCHANGED, SHCNF_IDLIST
  System::Call 'shell32::SHChangeNotify(i 0x08000000, i 0, p 0, p 0)'
  Pop $R7
  Pop $R6
  Pop $R5
  Pop $R4
!macroend

!macro NSIS_HOOK_PREUNINSTALL
  ; Stop + delete the service with System32 tools before its exe is deleted.
  !insertmacro FER474_STOP_SERVICE
  !insertmacro FER474_WAIT_UNLOCKED 0
  DetailPrint "FerrumIndexer: removing service"
  nsExec::Exec '"$SYSDIR\sc.exe" delete FerrumIndexer'
  Pop $0
  ; FER-604: an upgrade keeps the setting (the new exe has the same path); a real uninstall
  ; never leaves folders pointing at a deleted ferrum.exe.
  ${If} $UpdateMode <> 1
    !insertmacro FER604_RESTORE_EXPLORER
  ${EndIf}
  ; Data is purged only on a real uninstall with "Delete the application data" checked, and only
  ; by the exe from a Program Files install.
  ${If} $DeleteAppDataCheckboxState = 1
  ${AndIf} $UpdateMode <> 1
    Push $R9
    !insertmacro FER474_INSTDIR_OK
    ${If} $R9 = 1
    ${AndIf} ${FileExists} "$INSTDIR\ferrum-indexer.exe"
      DetailPrint "FerrumIndexer: removing its data"
      nsExec::ExecToLog '"$INSTDIR\ferrum-indexer.exe" uninstall --purge-data'
      Pop $0
    ${EndIf}
    Pop $R9
  ${EndIf}
!macroend
