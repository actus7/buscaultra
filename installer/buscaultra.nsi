; Instalador do BuscaUltra (NSIS 3, Unicode). Gerado por scripts\build.ps1:
;   makensis /DVERSION=2.0.0 /DSRC=<pasta dos .exe> /DLICENSES=<THIRD_PARTY_LICENSES.html> /DOUTFILE=<saída> installer\buscaultra.nsi
; Usa a mesma chave de desinstalação e pasta da antiga versão Tauri, então
; instalar por cima atualiza sem duplicar a entrada em "Aplicativos".

Unicode true
ManifestDPIAware true
SetCompressor /SOLID lzma
RequestExecutionLevel admin

!ifndef VERSION
  !error "Passe /DVERSION=x.y.z"
!endif
!ifndef SRC
  !error "Passe /DSRC=<pasta com BuscaUltra.exe, bu.exe, buscaultra-service.exe e buscaultra-handles.exe>"
!endif
!ifndef LICENSES
  !error "Passe /DLICENSES=<THIRD_PARTY_LICENSES.html gerado pelo cargo about>"
!endif
!ifndef OUTFILE
  !define OUTFILE "BuscaUltra_${VERSION}_x64-setup.exe"
!endif

!define PRODUCT "BuscaUltra"
!define PUBLISHER "Alex Schmitt"
!define REPO "https://github.com/actus7/buscaultra"
!define UNINSTKEY "Software\Microsoft\Windows\CurrentVersion\Uninstall\${PRODUCT}"
!define DIRKEY "Software\${PRODUCT}\${PRODUCT}"

Name "${PRODUCT}"
OutFile "${OUTFILE}"
InstallDir "$PROGRAMFILES64\${PRODUCT}"
InstallDirRegKey HKLM "${DIRKEY}" ""
VIProductVersion "${VERSION}.0"
VIAddVersionKey "ProductName" "${PRODUCT}"
VIAddVersionKey "FileDescription" "Instalador do ${PRODUCT}"
VIAddVersionKey "FileVersion" "${VERSION}"
VIAddVersionKey "ProductVersion" "${VERSION}"
VIAddVersionKey "CompanyName" "${PUBLISHER}"
VIAddVersionKey "LegalCopyright" "© 2026 ${PUBLISHER} · PolyForm Noncommercial 1.0.0"

!include "MUI2.nsh"
!include "FileFunc.nsh"
!define MUI_ICON "..\crates\gui\icons\icon.ico"
!define MUI_UNICON "..\crates\gui\icons\icon.ico"
!define MUI_ABORTWARNING
!define MUI_FINISHPAGE_RUN
!define MUI_FINISHPAGE_RUN_TEXT "Abrir o BuscaUltra"
!define MUI_FINISHPAGE_RUN_FUNCTION RunApp

!insertmacro MUI_PAGE_WELCOME
!define MUI_LICENSEPAGE_TEXT_TOP "O BuscaUltra é gratuito para uso pessoal e não comercial."
!insertmacro MUI_PAGE_LICENSE "..\LICENSE"
!insertmacro MUI_PAGE_DIRECTORY
!insertmacro MUI_PAGE_INSTFILES
!insertmacro MUI_PAGE_FINISH
!insertmacro MUI_UNPAGE_CONFIRM
!insertmacro MUI_UNPAGE_INSTFILES
!insertmacro MUI_LANGUAGE "PortugueseBR"

; O instalador roda elevado; abrir pelo Explorer devolve o app ao usuário comum.
Function RunApp
  Exec '"$WINDIR\explorer.exe" "$INSTDIR\BuscaUltra.exe"'
FunctionEnd

; O serviço avisa "parado" antes de o processo sair, e devolver a memória do índice pode levar
; minutos. Até lá o .exe segue preso e o serviço novo não abre. Só conta processos da sessão FILTER.
!macro WaitExit NAME FILTER
  DetailPrint "Aguardando ${NAME} encerrar..."
  nsExec::ExecToLog '"$SYSDIR\WindowsPowerShell\v1.0\powershell.exe" -NoProfile -NonInteractive -Command "$$limit = (Get-Date).AddMinutes(5); while (Get-Process -Name ${NAME} -ErrorAction SilentlyContinue | Where-Object { $$_.SessionId ${FILTER} }) { if ((Get-Date) -gt $$limit) { exit 1 }; Start-Sleep -Milliseconds 200 }"'
  Pop $0
!macroend

Section "BuscaUltra" SecMain
  SetShellVarContext all
  SetRegView 64

  ; Para o serviço antes de sobrescrever os binários (atualização).
  nsExec::ExecToLog '"$SYSDIR\WindowsPowerShell\v1.0\powershell.exe" -NoProfile -NonInteractive -Command "$$ErrorActionPreference = $\'Stop$\'; $$service = Get-Service -Name BuscaUltra -ErrorAction SilentlyContinue; if ($$service) { if ($$service.Status -ne $\'StopPending$\' -and $$service.Status -ne $\'Stopped$\') { $$service.Stop() }; $$service.WaitForStatus($\'Stopped$\', [TimeSpan]::FromSeconds(30)) }"'
  Pop $0
  StrCmp $0 0 +3
  DetailPrint "Não foi possível parar o serviço BuscaUltra ($0)."
  Abort
  !insertmacro WaitExit "buscaultra-service" "-eq 0"
  StrCmp $0 0 +3
  DetailPrint "O serviço BuscaUltra não encerrou. Reinicie o computador e instale de novo."
  Abort
  ; Agentes de IA mantêm "bu.exe mcp" aberto. Um programa em uso não pode ser sobrescrito, mas
  ; pode ser renomeado: a sessão do agente segue viva e a próxima já abre o novo. As cópias
  ; ainda em uso saem na atualização seguinte.
  Delete "$INSTDIR\bu.antigo-*.exe"
  IfFileExists "$INSTDIR\bu.exe" 0 bu_livre
  System::Call "kernel32::GetTickCount()i.r1"
  ClearErrors
  Rename "$INSTDIR\bu.exe" "$INSTDIR\bu.antigo-$1.exe"
  IfErrors 0 bu_livre
  nsExec::ExecToLog '"$SYSDIR\taskkill.exe" /F /T /IM bu.exe'
  Pop $0
  bu_livre:
  ClearErrors
  nsExec::ExecToLog '"$SYSDIR\taskkill.exe" /F /IM BuscaUltra.exe'
  Pop $0
  !insertmacro WaitExit "BuscaUltra" "-ge 0"
  StrCmp $0 0 +3
  DetailPrint "O BuscaUltra não encerrou. Feche o programa e instale de novo."
  Abort

  SetOutPath "$INSTDIR"
  ClearErrors
  File "${SRC}\BuscaUltra.exe"
  File "${SRC}\bu.exe"
  File "${SRC}\buscaultra-service.exe"
  File "${SRC}\buscaultra-handles.exe"
  File "${SRC}\buscaultra-taskmgr-launcher.exe"
  File "${SRC}\buscaultra-taskmgr-recover.exe"
  ; No modo silencioso, um arquivo em uso é pulado sem aviso.
  IfErrors 0 +3
  DetailPrint "Não foi possível substituir os programas do BuscaUltra."
  Abort
  ; Sem sessão aberta, a cópia antiga já sai aqui.
  Delete "$INSTDIR\bu.antigo-*.exe"
  File "/oname=LICENSE.txt" "..\LICENSE"
  File "/oname=THIRD_PARTY_LICENSES.html" "${LICENSES}"
  File "/oname=NOTICE.txt" "..\NOTICE"
  ; PawnIO (LGPL-2.1-or-later): somente a licença. Os módulos .bin ficam embutidos no serviço (conferidos por SHA-256); o driver não é instalado aqui.
  SetOutPath "$INSTDIR\PawnIO"
  File "/oname=COPYING.txt" "..\crates\service\vendor\pawnio\COPYING"
  SetOutPath "$INSTDIR"
  WriteUninstaller "$INSTDIR\uninstall.exe"
  CreateShortcut "$SMPROGRAMS\BuscaUltra.lnk" "$INSTDIR\BuscaUltra.exe"

  WriteRegStr HKLM "${DIRKEY}" "" "$INSTDIR"
  WriteRegStr HKLM "${UNINSTKEY}" "DisplayName" "${PRODUCT}"
  WriteRegStr HKLM "${UNINSTKEY}" "DisplayIcon" '"$INSTDIR\BuscaUltra.exe"'
  WriteRegStr HKLM "${UNINSTKEY}" "DisplayVersion" "${VERSION}"
  WriteRegStr HKLM "${UNINSTKEY}" "Publisher" "${PUBLISHER}"
  WriteRegStr HKLM "${UNINSTKEY}" "URLInfoAbout" "${REPO}"
  WriteRegStr HKLM "${UNINSTKEY}" "HelpLink" "${REPO}/issues"
  WriteRegStr HKLM "${UNINSTKEY}" "InstallLocation" '"$INSTDIR"'
  WriteRegStr HKLM "${UNINSTKEY}" "UninstallString" '"$INSTDIR\uninstall.exe"'
  WriteRegStr HKLM "${UNINSTKEY}" "MainBinaryName" "BuscaUltra.exe"
  WriteRegDWORD HKLM "${UNINSTKEY}" "NoModify" 1
  WriteRegDWORD HKLM "${UNINSTKEY}" "NoRepair" 1
  SectionGetSize ${SecMain} $0
  WriteRegDWORD HKLM "${UNINSTKEY}" "EstimatedSize" $0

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
  MessageBox MB_YESNO|MB_ICONQUESTION "Agentes de IA encontrados neste computador:$\r$\n$\r$\n$R1$\r$\nInstalar o MCP do BuscaUltra neles, para que possam buscar arquivos instantaneamente?$\r$\n(Pode ser alterado depois em Configurações > Agentes de IA.)" /SD IDNO IDNO bu_agents_done
  nsExec::ExecToLog '"$INSTDIR\bu.exe" agents install --detected'
  Pop $R0
  bu_agents_done:
SectionEnd

Function .onInit
  SetRegView 64
FunctionEnd

; Atualização automática do aplicativo: "/S /RELAUNCH" reabre o BuscaUltra
; (pelo Explorer, sem herdar a elevação do instalador).
Function .onInstSuccess
  ${GetParameters} $R0
  ClearErrors
  ${GetOptions} $R0 "/RELAUNCH" $R1
  IfErrors +2
  Exec '"$WINDIR\explorer.exe" "$INSTDIR\BuscaUltra.exe"'
FunctionEnd

Function un.onInit
  SetRegView 64
FunctionEnd

Section "Uninstall"
  SetShellVarContext all
  ; Remove o MCP dos agentes (não fatal).
  nsExec::ExecToLog '"$INSTDIR\bu.exe" agents uninstall --all'
  Pop $0
  nsExec::ExecToLog '"$SYSDIR\taskkill.exe" /F /T /IM bu.exe'
  Pop $0
  nsExec::ExecToLog '"$SYSDIR\taskkill.exe" /F /IM bu.antigo-*'
  Pop $0
  nsExec::ExecToLog '"$SYSDIR\taskkill.exe" /F /IM BuscaUltra.exe'
  Pop $0
  ; Devolve o Gerenciador de Tarefas e remove o início como administrador
  ; antes de apagar os arquivos (senão taskmgr.exe apontaria para o nada).
  nsExec::ExecToLog '"$INSTDIR\buscaultra-service.exe" cleanup'
  Pop $0
  StrCmp $0 0 +3
  DetailPrint "Não foi possível restaurar o Gerenciador de Tarefas ($0)."
  Abort
  nsExec::ExecToLog '"$INSTDIR\buscaultra-service.exe" uninstall'
  Pop $0
  StrCmp $0 0 +3
  DetailPrint "Não foi possível parar ou remover o serviço BuscaUltra ($0)."
  Abort
  !insertmacro WaitExit "buscaultra-service" "-eq 0"
  DeleteRegKey HKLM "Software\Classes\Directory\shell\BuscaUltra"
  DeleteRegKey HKLM "Software\Classes\Directory\Background\shell\BuscaUltra"
  DeleteRegKey HKLM "Software\Classes\Drive\shell\BuscaUltra"
  ; "Iniciar com o Windows" do usuário que desinstala.
  DeleteRegValue HKCU "Software\Microsoft\Windows\CurrentVersion\Run" "BuscaUltra"
  Sleep 500

  Delete "$SMPROGRAMS\BuscaUltra.lnk"
  Delete "$INSTDIR\BuscaUltra.exe"
  Delete "$INSTDIR\bu.exe"
  Delete "$INSTDIR\bu.antigo-*.exe"
  Delete "$INSTDIR\buscaultra-service.exe"
  Delete "$INSTDIR\buscaultra-handles.exe"
  Delete "$INSTDIR\buscaultra-taskmgr-launcher.exe"
  Delete "$INSTDIR\buscaultra-taskmgr-recover.exe"
  RMDir /r "$INSTDIR\Privileged"
  Delete "$INSTDIR\LICENSE.txt"
  Delete "$INSTDIR\THIRD_PARTY_LICENSES.html"
  Delete "$INSTDIR\NOTICE.txt"
  RMDir /r "$INSTDIR\PawnIO"
  RMDir /r "$INSTDIR\licenses"
  Delete "$INSTDIR\uninstall.exe"
  RMDir "$INSTDIR"
  DeleteRegKey HKLM "${UNINSTKEY}"
  DeleteRegKey HKLM "${DIRKEY}"
  DeleteRegKey /ifempty HKLM "Software\${PRODUCT}"
SectionEnd
