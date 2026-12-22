; Las actualizaciones ligeras no traen el lector, así que su desinstalador no lo conoce.
!macro NSIS_HOOK_POSTUNINSTALL
  ${If} $UpdateMode <> 1
    RMDir /r "$INSTDIR\reader"
    RMDir "$INSTDIR"
  ${EndIf}
!macroend
