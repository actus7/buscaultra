<p align="center">🇺🇸 <a href="README.md">Read in English</a></p>

<p align="center">
  <img src="docs/assets/banner-pt-BR.png" alt="BuscaUltra: ache qualquer arquivo do Windows no instante em que digita" width="100%">
</p>

<p align="center">
  <a href="https://github.com/actus7/buscaultra/releases/latest"><img alt="Versão" src="https://img.shields.io/github/v/release/actus7/buscaultra?label=vers%C3%A3o&color=0067c0"></a>
  <a href="https://github.com/actus7/buscaultra/releases"><img alt="Downloads" src="https://img.shields.io/github/downloads/actus7/buscaultra/total?label=downloads&color=6f42c1"></a>
  <a href="https://github.com/actus7/buscaultra/actions/workflows/ci.yml"><img alt="CI" src="https://img.shields.io/github/actions/workflow/status/actus7/buscaultra/ci.yml?branch=main&label=CI"></a>
  <img alt="Windows 10 e 11" src="https://img.shields.io/badge/Windows-10%20%7C%2011-0078d4?logo=windows&logoColor=white">
  <img alt="100% Rust" src="https://img.shields.io/badge/100%25-Rust-b7410e?logo=rust&logoColor=white">
  <a href="LICENSE"><img alt="Licença: PolyForm Noncommercial" src="https://img.shields.io/badge/licen%C3%A7a-PolyForm%20Noncommercial-2ea44f"></a>
</p>

<p align="center">
  <b>Busca instantânea de arquivos para Windows</b>, com interface moderna, busca dentro dos arquivos e integração com agentes de IA.<br>
  Gratuito para uso pessoal. Código-fonte aberto para ler, estudar e melhorar.
</p>

<p align="center">
  <a href="https://github.com/actus7/buscaultra/releases/latest"><b>⬇ Baixar o instalador</b></a>
  &nbsp;·&nbsp;
  <a href="https://actus7.github.io/buscaultra/pt-br/">Site</a>
  &nbsp;·&nbsp;
  <a href="#recursos">Recursos</a>
  &nbsp;·&nbsp;
  <a href="docs/pt-BR/SINTAXE.md">Sintaxe de busca</a>
  &nbsp;·&nbsp;
  <a href="#agentes-de-ia-mcp">Agentes de IA</a>
  &nbsp;·&nbsp;
  <a href="#compilar-a-partir-do-código">Compilar</a>
</p>

<p align="center">
  <img src="docs/assets/demo.gif" alt="Digitando no BuscaUltra: os resultados aparecem a cada tecla, com prévia da foto no painel lateral" width="92%">
</p>

## Por que o BuscaUltra

A busca do Windows varre pastas e depende de um índice que nunca está completo. O BuscaUltra lê a **tabela mestra de arquivos (MFT)** do NTFS diretamente e acompanha cada mudança pelo **USN Journal**. O resultado é um índice de todos os arquivos do computador, sempre atualizado, que responde enquanto você digita.

| | |
|---|---|
| ⚡ **Instantâneo** | 6,8 milhões de itens em três unidades, respostas em 30 a 100 ms. |
| 🔄 **Sempre em dia** | Arquivo criado, renomeado ou apagado aparece ou some na hora, sem reindexar. |
| 🔎 **Dentro dos arquivos** | Modo Conteúdo procura em arquivos de texto e código, com o trecho destacado na prévia. |
| 🧭 **Sintaxe poderosa** | `*.pdf`, `size:>1gb`, `dm:hoje`, `ext:`, `regex:`, `dupe:`… com apelidos em português. |
| 🤖 **Feito para agentes de IA** | Servidor MCP com navegação de código: definições, referências, raio de impacto e grep com linhas, em qualquer projeto do disco, sem indexar nada. |
| 🗺️ **Veja o que ocupa o disco** | Modo Espaço: treemap com relevo de qualquer unidade, na hora e ao vivo, direto do índice. Sem varredura. |
| 🦀 **100% Rust** | Serviço, interface, linha de comando e servidor MCP: tudo em Rust. Sem navegador embutido, sem runtime. |
| 🚀 **Atualiza sozinho** | Avisa quando sai versão nova: um clique em **Atualizar** e pronto. |

<sub>Medido com o `bu.exe` (contando o início do processo) num computador com 6.804.396 itens indexados, versão de release.</sub>

## Recursos

### Busca enquanto você digita

- Cada palavra precisa aparecer no nome: `relatorio 2026` acha "Relatório anual 2026.pdf".
- **Em:** limita a busca a uma pasta. Escolha no menu, arraste a pasta para a janela ou use "Buscar nesta pasta com BuscaUltra" no Explorador.
- Filtros rápidos por tipo (Documentos, Imagens, Áudio, Vídeo…), data e tamanho.
- Favoritos, histórico e exportação dos resultados (CSV, TXT ou EFU).

### Busca dentro dos arquivos

<p align="center">
  <img src="docs/assets/content.png" alt="Modo Conteúdo: busca por 'prazo de entrega' com o trecho destacado na prévia do arquivo" width="88%">
</p>

No modo **Conteúdo** (`Alt+T`), o BuscaUltra procura o texto dentro dos arquivos. Um índice de conteúdo construído em segundo plano acelera a busca, e o que ainda não foi indexado é lido na hora, em paralelo, com as permissões de quem está buscando.

### Veja o que ocupa o disco

<p align="center">
  <img src="docs/assets/space.png" alt="Modo Espaço: treemap com relevo de uma unidade, com as pastas por tamanho à esquerda e os totais por tipo embaixo" width="88%">
</p>

O modo **Espaço** mostra qualquer unidade como um treemap: cada arquivo é um bloco do tamanho que ocupa, com a cor do tipo e um relevo 3D "almofadado" que faz as pastas aparecerem como saliências dentro de saliências.

- Abre em fração de segundo, sem varredura: os totais das pastas vêm do índice que já está na memória.
- Atualiza sozinho enquanto arquivos são criados ou apagados (USN Journal).
- Árvore de pastas por tamanho, totais por tipo (vídeos, imagens, compactados, sistema…) e capacidade da unidade.
- Duplo clique numa pasta entra nela; as migalhas e o Backspace voltam. Digitar na busca destaca no mapa os arquivos e pastas que casam.
- Botão direito com as ações de sempre: abrir, mostrar na pasta, copiar caminho, Lixeira.

### Tema claro e escuro, do jeito do Windows

<p align="center">
  <img src="docs/assets/themes.png" alt="A mesma busca nos temas claro e escuro, com a miniatura da foto no painel de detalhes" width="88%">
</p>

Segue o tema e a cor de destaque do sistema. O painel de detalhes mostra a miniatura do Windows, a prévia de texto e as informações do arquivo.

### Gerenciador de tarefas

Oito abas na barra superior: Busca, Espaço, Processos, Desempenho, Histórico, Conexões, Serviços e Inicialização. Os processos são agrupados em aplicativos, segundo plano e Windows, com visão em árvore e por usuário. Cada ação (encerrar, prioridade, modo de eficiência, suspender, regras) confere se é o mesmo processo que você viu e recusa processos críticos. O Desempenho mostra CPU (núcleos P e E), memória, discos, rede, GPUs, NPU e bateria, com gráficos ao vivo. O Histórico guarda 30 dias de uso. Serviços e inicialização podem ser alterados como o Windows faz, e todas as listas exportam para CSV.

Ações que exigem administrador passam pelo serviço do BuscaUltra, que confere quem o chama. Os sensores de hardware (temperatura, potência, rotação das ventoinhas) dependem do driver PawnIO, que só é instalado depois da sua aprovação.

### Integrado ao Windows

Arrastar para outros apps, copiar e recortar arquivos, lixeira, renomear, propriedades, "Abrir com", terminal na pasta, executar como administrador, atalho global, bandeja e início com o Windows.

| Ação | Atalho |
|---|---|
| Mostrar ou ocultar de qualquer lugar | `Ctrl+Alt+Espaço` (configurável) |
| Abrir / mostrar na pasta | `Enter` / `Ctrl+Enter` |
| Copiar / recortar arquivos | `Ctrl+C` / `Ctrl+X` |
| Copiar caminho completo | `Ctrl+Shift+C` |
| Renomear / Lixeira / excluir de vez | `F2` / `Del` / `Shift+Del` |
| Menu de contexto / propriedades | `Shift+F10` / `Alt+Enter` |
| Favoritar busca / exportar | `Ctrl+D` / `Ctrl+E` |
| Painel de detalhes / modo Conteúdo | `Alt+P` / `Alt+T` |
| Maiúsculas, palavra inteira, caminho, regex | `Alt+C`, `Alt+W`, `Alt+U`, `Alt+R` |
| Ajuda da sintaxe | `F1` |

### Sintaxe de busca

```text
*.iso size:>1gb                     imagens de disco grandes
dm:hoje !ext:tmp;log                o que mudou hoje, sem temporários
pasta: node_modules depth:<4        pastas node_modules perto da raiz
ext:txt content:"contrato"          arquivos de texto que mencionam "contrato"
dupe: pic:                          fotos com nome repetido
regex:"^IMG_\d{8}"                  fotos de celular
```

Referência completa em [docs/pt-BR/SINTAXE.md](docs/pt-BR/SINTAXE.md).

### Linha de comando

```text
bu relatorio *.pdf            caminhos completos, um por linha
bu -n 20 -s size -d ext:iso   as 20 maiores imagens .iso
bu --size dm:hoje             com tamanho e data
bu --status                   estado do índice
```

## Agentes de IA (MCP)

O `bu.exe mcp` é um servidor [MCP](https://modelcontextprotocol.io) (stdio) que permite a um agente de IA mapear um projeto e rastrear o que uma mudança afeta, sem varrer pastas nem ler arquivos inteiros.

Como funciona: o serviço já conhece todos os arquivos do disco (MFT + USN Journal) e os trigramas de todo arquivo de texto, sempre em dia. Uma consulta reduz o projeto, em milissegundos, aos poucos arquivos que podem conter um nome, e só esses passam pelo [tree-sitter](https://tree-sitter.github.io/) (Rust, TypeScript/TSX, JavaScript, Python, C#, Go, Java). As respostas são precisas desde a primeira chamada, em qualquer projeto do disco, sem etapa de indexação e sem resultado velho depois de uma edição. O `.gitignore` é respeitado.

| Ferramenta | O que faz |
|---|---|
| `project_overview` | Mapa do projeto: tipos de arquivo, manifestos (`Cargo.toml`, `package.json`, `*.csproj`…), árvore de pastas com contagens, maiores e alterados por último. |
| `find_symbol` | Onde algo é definido: `arquivo:linha`, tipo e assinatura. Aceita `*` (`run_*`). |
| `find_references` | Todos os usos de um identificador, agrupados por arquivo, com o tipo (`call`, `implementation`, `use`) e a função ou classe que contém cada um. Ignora comentários e textos; Markdown, JSON, YAML e TOML aparecem como linhas de texto. |
| `impact` | Raio de impacto: quem usa o símbolo, quem usa esses, e assim por diante, em árvore de `arquivo:linha`. |
| `file_outline` | Esqueleto de um arquivo (definições aninhadas com intervalo de linhas), uma fração do custo de lê-lo. |
| `grep` | Linhas que casam com um texto ou regex, com contexto, em qualquer arquivo de texto do projeto. |
| `recent_changes` | Arquivos alterados desde um momento (`30m`, `2h`, data ISO), do mais recente ao mais antigo. |
| `search_files` | Busca por nome (`query`), dentro de uma pasta ou projeto e por texto dentro dos arquivos (`content`). |
| `disk_usage` | O que ocupa espaço: tamanho por pasta, por nível, com espaço livre e totais por tipo. |
| `find_junk` | O que dá para liberar: pastas recriáveis, caches e temporários, e os maiores arquivos. Nunca apaga. |
| `find_duplicates` | Arquivos com conteúdo idêntico, agrupados do que mais desperdiça espaço ao que menos. |
| `list_processes`, `process_details` | Processos com CPU, memória, disco, rede e GPU agora; caminho, linha de comando, pai e filhos de um deles. |
| `system_performance`, `system_history` | CPU, memória, discos (com saúde), rede, GPU, sensores e bateria agora; e o que pesou nas últimas horas ou dias. |
| `list_connections`, `list_services`, `list_startup`, `who_uses` | Conexões de rede, serviços, o que inicia com o Windows e quem está usando um arquivo. |
| `app_settings`, `action_log` | Nível de permissão do agente, configuração do BuscaUltra e registro das ações. |
| `index_status` | Unidades indexadas, quantidade de itens e progresso do índice de conteúdo. |

As consultas são livres. As **ações** seguem o nível que você dá a cada agente em **Configurações › Agentes de IA**:

| Nível | O que acontece com uma ação |
|---|---|
| Só leitura | É negada. |
| Confirmar cada ação (padrão) | Abre uma janela no BuscaUltra com o pedido completo e espera você permitir ou negar. |
| Acesso total | É executada direto. |

| Ação | O que faz |
|---|---|
| `delete_files`, `force_delete` | Envia para a Lixeira (ou apaga de vez, se pedido); remove o que está em uso. |
| `move_files`, `copy_files`, `rename_files`, `create_folder`, `open_file` | Organiza arquivos, sem nunca sobrescrever, e abre itens na sua tela. |
| `end_process`, `set_process`, `set_process_rule`, `dump_process`, `run_program`, `restart_explorer` | Encerra, ajusta, cria regras, grava despejo e inicia programas. |
| `control_service`, `close_connection`, `set_startup_item` | Serviços do Windows, conexões TCP e itens de inicialização. |
| `rescan_index`, `set_index_settings`, `set_app_feature` | Índice e recursos do BuscaUltra. |

Em qualquer nível, toda ação fica no registro, uma aprovação vale uma vez e só para aquele alvo, e pastas do Windows, processos críticos e serviços essenciais são recusados. Isso protege contra um agente que se engana ou é induzido a erro, não contra um programa malicioso: o nome do agente é o que ele mesmo informa, e um programa que já roda na sua conta não precisa do BuscaUltra para agir.

Uma mudança típica: `project_overview` → `find_symbol` → `find_references` ou `impact` → `file_outline` → editar → `recent_changes` para conferir tudo o que foi tocado.

```text
find_references  name=run_elevated  project=E:\projetos\buscaultra

3 referência(s) de "run_elevated" em 3 arquivo(s); definido em crates\gui\src\shell.rs:74
crates\gui\src\app\mod.rs
  410 call em method install_service: shell::run_elevated(&svc.to_string_lossy(), "install")
crates\gui\src\app\settings.rs
  546 call em method elevate: .and_then(|exe| shell::run_elevated(&exe.to_string_lossy(), …));
crates\gui\src\update.rs
  152 call em function install: … crate::shell::run_elevated(&path.to_string_lossy(), "/S /RELAUNCH"));
```

O instalador detecta os agentes do computador (Claude Code, Claude Desktop, Cursor, Windsurf, VS Code, Gemini CLI, Codex CLI) e oferece a integração. Depois, ligue ou desligue em **Configurações › Agentes de IA** ou com `bu agents`. Para outros agentes:

```json
{
  "mcpServers": {
    "buscaultra": {
      "command": "C:\\Program Files\\BuscaUltra\\bu.exe",
      "args": ["mcp"]
    }
  }
}
```

## Instalação

1. Baixe `BuscaUltra_x.y.z_x64-setup.exe` na [página de releases](https://github.com/actus7/buscaultra/releases/latest).
2. Execute. O instalador pede permissão de administrador uma vez, para instalar o serviço de indexação.
3. Pronto: abra pelo menu Iniciar ou com `Ctrl+Alt+Espaço`.

Depois disso, o BuscaUltra se mantém atualizado: a cada 30 minutos ele verifica se há versão nova e, se houver, o botão **Atualizar** aparece na barra. Um clique baixa e instala a nova versão, e o app reabre sozinho. Para verificar na hora ou desligar a verificação, use **Configurações › Sobre › Atualizações**.

> [!NOTE]
> O instalador ainda não tem assinatura digital. Se o SmartScreen avisar, clique em **Mais informações › Executar assim mesmo**. Para conferir o download, compare `(Get-FileHash .\BuscaUltra_x.y.z_x64-setup.exe).Hash` com o `SHA256SUMS.txt` da release.

Instalação silenciosa: `BuscaUltra_x.y.z_x64-setup.exe /S`. Requer Windows 10 ou 11 (x64).

O instalador copia `BuscaUltra.exe`, `buscaultra-service.exe` e `bu.exe` para `C:\Program Files\BuscaUltra`, instala o serviço **BuscaUltra** (início automático) e adiciona "Buscar nesta pasta com BuscaUltra" ao menu das pastas. A desinstalação, em Configurações › Aplicativos, remove tudo isso. Configuração e log ficam em `%ProgramData%\BuscaUltra`.

## Como funciona

```mermaid
flowchart LR
    subgraph Usuário
        GUI["BuscaUltra.exe<br/>interface (egui)"]
        CLI["bu.exe<br/>linha de comando e MCP"]
        AI["Agentes de IA"]
    end
    subgraph Serviço["buscaultra-service.exe (serviço do Windows)"]
        IDX["Índice em memória<br/>nomes, tamanhos, datas"]
        CNT["Índice de conteúdo<br/>trigramas + Roaring bitmaps"]
    end
    NTFS[("NTFS<br/>MFT + USN Journal")]
    AI -- MCP stdio --> CLI
    GUI -- named pipe --> IDX
    CLI -- named pipe --> IDX
    IDX --- CNT
    NTFS -- leitura direta e mudanças em tempo real --> IDX
```

| Pasta | Conteúdo |
|---|---|
| `crates/core` | índice, leitor de MFT, USN Journal, varredura, linguagem de busca, protocolo IPC |
| `crates/content` | índice de conteúdo (trigramas, segmentos mapeados em memória) |
| `crates/service` | serviço do Windows: gerência de volumes e servidor do pipe |
| `crates/code` | navegação de código: definições e referências com tree-sitter, regras do `.gitignore`, busca de linhas |
| `crates/cli` | `bu.exe` e o servidor MCP |
| `crates/gui` | aplicativo desktop em egui/eframe |
| `installer`, `scripts` | instalador NSIS e build |

Detalhes em [docs/pt-BR/ARQUITETURA.md](docs/pt-BR/ARQUITETURA.md).

## Privacidade e segurança

- Tudo fica no seu computador. O BuscaUltra não coleta dados. A única conexão é a verificação de atualizações, que consulta as releases públicas deste repositório no GitHub e pode ser desligada nas Configurações.
- O serviço roda como SYSTEM, mas o pipe aceita só usuários locais autenticados. Conexões remotas são recusadas.
- A busca dentro dos arquivos lê o conteúdo **com as permissões de quem busca**: ninguém lê arquivos aos quais não tem acesso.
- Alterar o índice exige administrador. "Desbloquear…" eleva só as Configurações, e o app volta ao modo normal ao fechá-las.
- Como em todo indexador do NTFS, os **nomes** de arquivos do volume ficam visíveis para usuários locais.

Encontrou uma vulnerabilidade? Veja o [SECURITY](docs/pt-BR/SECURITY.md).

## Compilar a partir do código

Requisitos: Windows 10 ou 11, [Rust](https://rustup.rs) 1.91+ (`x86_64-pc-windows-msvc`). Para o instalador, também [NSIS 3](https://nsis.sourceforge.io) (`winget install NSIS.NSIS`) e `cargo install cargo-about --locked --features cli`.

```powershell
# testes e lint
cargo test --workspace --locked
cargo clippy --workspace --all-targets -- -D warnings

# desenvolvimento, sem instalar o serviço
# terminal 1: serviço em primeiro plano (sem administrador ele usa varredura em vez da MFT)
$env:BUSCAULTRA_DATA = "$PWD\target\dev-data"; cargo run -p buscaultra-service -- console
# terminal 2: interface
cargo run -p buscaultra

# instalador
powershell -ExecutionPolicy Bypass -File scripts\build.ps1
# → target\release\bundle\BuscaUltra_<versão>_x64-setup.exe + SHA256SUMS.txt
```

O teste do leitor de MFT usa uma imagem NTFS real criada por `scripts/mk-ntfs-image.sh` (WSL + ntfs-3g). Sem a imagem, esse teste é pulado.

## Contribuir

Bugs, ideias e pull requests são bem-vindos. Leia o [guia de contribuição](docs/pt-BR/CONTRIBUTING.md) e o [Código de Conduta](docs/pt-BR/CODE_OF_CONDUCT.md). As mudanças de cada versão estão no [CHANGELOG.md](CHANGELOG.md) (em inglês).

## Licença

O BuscaUltra é **código-fonte disponível** sob a [PolyForm Noncommercial 1.0.0](LICENSE).

| ✅ Pode | ❌ Não pode |
|---|---|
| Usar de graça em casa, nos estudos e em projetos pessoais | Vender o BuscaUltra ou cobrar por ele |
| Usar em escolas, ONGs, órgãos públicos e instituições de pesquisa | Usar com fins comerciais, como dentro de uma empresa |
| Ler, modificar e compartilhar o código, mantendo a licença e o aviso de copyright | Incluir o código em produtos ou serviços comerciais |

Quer usar com fins comerciais? Abra uma [issue](https://github.com/actus7/buscaultra/issues) para conversarmos sobre uma licença comercial.

Copyright © 2026 Alex Schmitt. As licenças dos componentes de terceiros acompanham o instalador (`THIRD_PARTY_LICENSES.html`).
