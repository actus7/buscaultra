; Ganchos do instalador NSIS gerado pelo Tauri.
; - para o serviço antes de sobrescrever os binários (atualização)
; - instala/inicia o serviço e o menu de contexto do Explorer
; - remove o serviço e as entradas do Explorer na desinstalação

!macro NSIS_HOOK_PREINSTALL
  nsExec::ExecToLog '"$SYSDIR\WindowsPowerShell\v1.0\powershell.exe" -NoProfile -NonInteractive -Command "$$ErrorActionPreference = $\'Stop$\'; $$service = Get-Service -Name BuscaUltra -ErrorAction SilentlyContinue; if ($$service) { if ($$service.Status -ne $\'StopPending$\' -and $$service.Status -ne $\'Stopped$\') { $$service.Stop() }; $$service.WaitForStatus($\'Stopped$\', [TimeSpan]::FromSeconds(30)) }"'
  Pop $0
  StrCmp $0 0 +3
  DetailPrint "Não foi possível parar o serviço BuscaUltra ($0)."
  Abort
  ; Agentes de IA mantêm "bu.exe mcp" aberto; sem isso a cópia falha. Eles reconectam sozinhos.
  nsExec::ExecToLog '"$SYSDIR\taskkill.exe" /F /T /IM bu.exe'
  Pop $0
!macroend

!macro NSIS_HOOK_POSTINSTALL
  nsExec::ExecToLog '"$INSTDIR\buscaultra-service.exe" install'
  Pop $0
  StrCmp $0 0 +3
  DetailPrint "Não foi possível instalar ou iniciar o serviço BuscaUltra ($0)."
  Abort
  WriteRegStr HKLM "Software\Classes\Directory\shell\BuscaUltra" "" "Buscar nesta pasta com BuscaUltra"
  WriteRegStr HKLM "Software\Classes\Directory\shell\BuscaUltra" "Icon" '"$INSTDIR\BuscaUltra.exe",0'
  WriteRegStr HKLM "Software\Classes\Directory\shell\BuscaUltra\command" "" '"$INSTDIR\BuscaUltra.exe" --folder "%V\."'
  WriteRegStr HKLM "Software\Classes\Directory\Background\shell\BuscaUltra" "" "Buscar nesta pasta com BuscaUltra"
  WriteRegStr HKLM "Software\Classes\Directory\Background\shell\BuscaUltra" "Icon" '"$INSTDIR\BuscaUltra.exe",0'
  WriteRegStr HKLM "Software\Classes\Directory\Background\shell\BuscaUltra\command" "" '"$INSTDIR\BuscaUltra.exe" --folder "%V\."'
  WriteRegStr HKLM "Software\Classes\Drive\shell\BuscaUltra" "" "Buscar nesta unidade com BuscaUltra"
  WriteRegStr HKLM "Software\Classes\Drive\shell\BuscaUltra" "Icon" '"$INSTDIR\BuscaUltra.exe",0'
  WriteRegStr HKLM "Software\Classes\Drive\shell\BuscaUltra\command" "" '"$INSTDIR\BuscaUltra.exe" --folder "%V\."'
  ; MCP para agentes de IA detectados (Claude, Codex, Cursor...). Opcional e não fatal.
  ; Instalação silenciosa (implantação por TI) não altera configurações dos usuários.
  IfSilent bu_agents_done
  nsExec::ExecToStack '"$INSTDIR\bu.exe" agents names'
  Pop $R0
  Pop $R1
  StrCmp $R0 0 0 bu_agents_done
  StrCpy $R2 $R1 1
  StrCmp $R2 "" bu_agents_done
  StrCmp $R2 "$\r" bu_agents_done
  StrCmp $R2 "$\n" bu_agents_done
  MessageBox MB_YESNO|MB_ICONQUESTION "Agentes de IA encontrados neste computador:$\r$\n$\r$\n$R1$\r$\nInstalar o MCP do BuscaUltra neles, para que possam buscar arquivos instantaneamente?$\r$\n(Pode ser alterado depois em Configurações > Agentes.)" /SD IDNO IDNO bu_agents_done
  nsExec::ExecToLog '"$INSTDIR\bu.exe" agents install --detected'
  Pop $R0
  bu_agents_done:
!macroend

!macro NSIS_HOOK_PREUNINSTALL
  ; Remove o MCP dos agentes (não fatal).
  nsExec::ExecToLog '"$INSTDIR\bu.exe" agents uninstall --all'
  Pop $0
  nsExec::ExecToLog '"$SYSDIR\taskkill.exe" /F /T /IM bu.exe'
  Pop $0
  nsExec::ExecToLog '"$INSTDIR\buscaultra-service.exe" uninstall'
  Pop $0
  StrCmp $0 0 +3
  DetailPrint "Não foi possível parar ou remover o serviço BuscaUltra ($0)."
  Abort
  DeleteRegKey HKLM "Software\Classes\Directory\shell\BuscaUltra"
  DeleteRegKey HKLM "Software\Classes\Directory\Background\shell\BuscaUltra"
  DeleteRegKey HKLM "Software\Classes\Drive\shell\BuscaUltra"
!macroend
