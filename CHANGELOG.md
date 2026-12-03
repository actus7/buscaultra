# Histórico de versões

Todas as mudanças relevantes do BuscaUltra ficam registradas aqui.
O formato segue o [Keep a Changelog](https://keepachangelog.com/pt-BR/1.1.0/) e as versões seguem o [Versionamento Semântico](https://semver.org/lang/pt-BR/).

## [Não lançado]

## [1.1.0] - 2026-12-03

### Adicionado
- Atualização automática: a cada 30 minutos o BuscaUltra verifica se há versão nova no GitHub. Se houver, o botão **Atualizar** pulsa na barra, e um clique baixa e instala a versão nova e reabre o aplicativo. Em Configurações › Sobre dá para buscar atualizações na hora ou desligar a verificação.
- Código-fonte público sob a licença [PolyForm Noncommercial 1.0.0](LICENSE): gratuito para uso pessoal e não comercial.
- MCP: `search_files` aceita `folder` (buscar só dentro de uma pasta) e `content` (texto dentro dos arquivos). O `query` passou a ser opcional.
- O menu de contexto abre pelo teclado (Shift+F10), sob a linha selecionada.
- Anel de foco do teclado nas pílulas, nas cápsulas de tipo e no seletor Nome/Conteúdo, que agora também troca com Espaço.
- Selo "Modo administrador" nas Configurações quando abertas com "Desbloquear…".
- A aba Sobre mostra a licença, o link do código-fonte e as licenças de terceiros.
- O instalador mostra a licença e instala `LICENSE.txt` e `THIRD_PARTY_LICENSES.html`.

### Alterado
- Uma busca nova cancela a leitura de conteúdo da busca anterior, que ficou obsoleta. Digitar rápido no modo Conteúdo não enfileira leituras inúteis.
- Depois de "Desbloquear…", fechar as Configurações devolve o BuscaUltra ao modo normal (sem administrador). Numa janela elevada, o Windows bloqueia arrastar e soltar com o Explorador.
- MCP: `index_status` responde em português legível ("C: · NTFS · tempo real (MFT) · pronto · 4431181 itens") e mostra o progresso do índice de conteúdo.
- Menu de contexto com largura fixa e "Excluir" alinhado aos demais itens.

### Corrigido
- O escopo "Em:" (pasta) não aparece mais destacado nos resultados como se fosse o termo buscado.

## [1.0.0] - 2026-12-02

Primeira versão.

### Adicionado
- Índice em tempo real lido da MFT do NTFS e mantido pelo USN Journal, com varredura para outros sistemas de arquivos.
- Sintaxe de busca completa (curingas, `ext:`, `size:`, `dm:`, `regex:`, `content:`, `dupe:`), com apelidos em português.
- Interface em egui com tema claro e escuro, cor de destaque do Windows, filtros rápidos, escopo "Em:", painel de detalhes com miniatura e prévia, favoritos e histórico.
- Busca dentro dos arquivos com índice de conteúdo em segundo plano.
- Integração com o Windows: arrastar e soltar, área de transferência, lixeira, renomear, propriedades, "Abrir com", terminal, atalho global, bandeja e menu "Buscar nesta pasta com BuscaUltra" no Explorador.
- `bu.exe` na linha de comando e servidor MCP (`bu mcp`) para agentes de IA.
- Instalador NSIS com serviço do Windows.

[Não lançado]: https://github.com/actus7/buscaultra/compare/v1.1.0...HEAD
[1.1.0]: https://github.com/actus7/buscaultra/releases/tag/v1.1.0
[1.0.0]: https://github.com/actus7/buscaultra/commit/5461c44
