; NSIS installer hooks (Tauri). Program data lives next to the exe, in the data folder (section 5),
; while the standard "Delete the application data" checkbox only removes folders named by identifier.
; So data is removed here if the user ticked that checkbox.

!macro NSIS_HOOK_POSTUNINSTALL
  ${If} $DeleteAppDataCheckboxState = 1
    RMDir /r "$INSTDIR\data"
    RMDir "$INSTDIR"
  ${EndIf}
!macroend
