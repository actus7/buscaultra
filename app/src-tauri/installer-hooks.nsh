; Ganchos do instalador NSIS gerado pelo Tauri.
; - para o serviço antes de sobrescrever os binários (atualização)
; - instala/inicia o serviço e o menu de contexto do Explorer
; - remove tudo na desinstalação

!macro NSIS_HOOK_PREINSTALL
  nsExec::Exec '"$SYSDIR\sc.exe" stop BuscaUltra'
  Sleep 1500
!macroend

!macro NSIS_HOOK_POSTINSTALL
  nsExec::ExecToLog '"$INSTDIR\buscaultra-service.exe" install'
  WriteRegStr HKLM "Software\Classes\Directory\shell\BuscaUltra" "" "Buscar nesta pasta com BuscaUltra"
  WriteRegStr HKLM "Software\Classes\Directory\shell\BuscaUltra" "Icon" '"$INSTDIR\BuscaUltra.exe",0'
  WriteRegStr HKLM "Software\Classes\Directory\shell\BuscaUltra\command" "" '"$INSTDIR\BuscaUltra.exe" --folder "%V"'
  WriteRegStr HKLM "Software\Classes\Directory\Background\shell\BuscaUltra" "" "Buscar nesta pasta com BuscaUltra"
  WriteRegStr HKLM "Software\Classes\Directory\Background\shell\BuscaUltra" "Icon" '"$INSTDIR\BuscaUltra.exe",0'
  WriteRegStr HKLM "Software\Classes\Directory\Background\shell\BuscaUltra\command" "" '"$INSTDIR\BuscaUltra.exe" --folder "%V"'
  WriteRegStr HKLM "Software\Classes\Drive\shell\BuscaUltra" "" "Buscar nesta unidade com BuscaUltra"
  WriteRegStr HKLM "Software\Classes\Drive\shell\BuscaUltra" "Icon" '"$INSTDIR\BuscaUltra.exe",0'
  WriteRegStr HKLM "Software\Classes\Drive\shell\BuscaUltra\command" "" '"$INSTDIR\BuscaUltra.exe" --folder "%V"'
!macroend

!macro NSIS_HOOK_PREUNINSTALL
  nsExec::ExecToLog '"$INSTDIR\buscaultra-service.exe" uninstall'
  DeleteRegKey HKLM "Software\Classes\Directory\shell\BuscaUltra"
  DeleteRegKey HKLM "Software\Classes\Directory\Background\shell\BuscaUltra"
  DeleteRegKey HKLM "Software\Classes\Drive\shell\BuscaUltra"
!macroend
