# BuscaUltra

Busca instantânea de arquivos para Windows, no estilo do [Everything](https://www.voidtools.com/), com uma interface moderna.

- **Instantâneo**: lê a MFT do NTFS diretamente — milhões de arquivos indexados em segundos.
- **Sempre atualizado**: acompanha o USN Journal; arquivos criados, renomeados ou apagados aparecem/somem na hora.
- **Sintaxe compatível com o Everything** (`*.pdf`, `size:>1gb`, `dm:today`, `ext:`, `regex:`, `content:`, `dupe:`…) **mais apelidos em português** (`dm:hoje`, `pasta:`, `imagem:`, `dc:31/12/2023`…).
- **Interface moderna**: cor de destaque do Windows, tema claro/escuro, seletor "Em:" para buscar só numa pasta (ou arrastar a pasta para a janela), busca por nome ou dentro dos arquivos, filtros rápidos por tipo/data/tamanho, painel de detalhes com miniatura do Windows e prévia de texto, favoritos e histórico, destaque do termo buscado.
- **Indexação em segundo plano**: a busca funciona enquanto o índice é construído; o progresso aparece só na barra de status.
- **Integração com o Windows**: arrastar para outros apps, copiar/recortar arquivos, lixeira, renomear, propriedades, "Abrir com", terminal na pasta, executar como administrador, menu "Buscar nesta pasta com BuscaUltra" no Explorer, atalho global (`Ctrl+Alt+Espaço`), bandeja e início com o Windows.
- **Linha de comando**: `bu.exe` (equivalente ao `es.exe`).

## Instalação

Execute `BuscaUltra_1.0.0_x64-setup.exe` (pede permissão de administrador uma vez para instalar o serviço de indexação).

Instalação silenciosa: `BuscaUltra_1.0.0_x64-setup.exe /S`

O instalador:
1. copia `BuscaUltra.exe`, `buscaultra-service.exe` e `bu.exe` para `C:\Program Files\BuscaUltra`;
2. instala e inicia o serviço **BuscaUltra** (LocalSystem, início automático, reinício em caso de falha);
3. adiciona "Buscar nesta pasta com BuscaUltra" ao menu de contexto de pastas e unidades.

A desinstalação (Configurações › Aplicativos) remove serviço e menu de contexto. Configuração e log ficam em `%ProgramData%\BuscaUltra`.

## Uso rápido

| Ação | Como |
|---|---|
| Mostrar/ocultar de qualquer lugar | `Ctrl+Alt+Espaço` (configurável) |
| Abrir / mostrar na pasta | `Enter` / `Ctrl+Enter` (ou duplo clique) |
| Copiar / recortar arquivos | `Ctrl+C` / `Ctrl+X` — cole no Explorer |
| Copiar caminho completo | `Ctrl+Shift+C` |
| Renomear / Lixeira / excluir de vez | `F2` / `Del` / `Shift+Del` |
| Propriedades | `Alt+Enter` |
| Favoritar busca / exportar | `Ctrl+D` / `Ctrl+E` (CSV, TXT ou EFU) |
| Painel de detalhes | `Alt+P` |
| Buscar por nome / dentro dos arquivos | `Alt+T` |
| Opções: maiúsculas, palavra, caminho, regex | `Alt+C`, `Alt+W`, `Alt+U`, `Alt+R` |
| Sintaxe | `F1` |

Sintaxe completa em [docs/SINTAXE.md](docs/SINTAXE.md).

### Linha de comando

```
bu relatorio *.pdf            caminhos completos, um por linha
bu -n 20 -s size -d ext:iso   20 maiores .iso
bu --size dm:hoje             com tamanho e data
bu --status                   estado do índice
```

`bu mcp` expõe busca e estado do índice a agentes de IA via stdio. A aba **Configurações → Agentes de IA** e o comando `bu agents` permitem instalar ou remover a integração na conta atual. Remova a integração em cada conta antes de desinstalar o aplicativo.

## Arquitetura

```
┌─────────────────────┐   named pipe    ┌──────────────────────────────┐
│ BuscaUltra.exe      │ ◄────────────► │ buscaultra-service.exe       │
│ (egui, usuário)     │  \\.\pipe\     │ (serviço, LocalSystem)       │
│ interface, ações    │  buscaultra    │ MFT + USN → índice em RAM    │
└─────────────────────┘                │ busca paralela (rayon)       │
┌─────────────────────┐                └──────────────────────────────┘
│ bu.exe (CLI)        │ ◄──────────────────────┘
└─────────────────────┘
```

Detalhes em [docs/ARQUITETURA.md](docs/ARQUITETURA.md).

| Pasta | Conteúdo |
|---|---|
| `crates/core` | índice, leitor de MFT, USN Journal, varredura, linguagem de busca, protocolo IPC |
| `crates/service` | serviço Windows (gerência de volumes + servidor de pipe) |
| `crates/cli` | `bu.exe` |
| `crates/gui` | aplicativo desktop em egui/eframe (interface, bandeja, atalho, shell do Windows) |
| `installer` | script do instalador (NSIS) |
| `scripts` | build do instalador e utilidades de teste |

## Compilar

Requisitos: Rust 1.91+ (`x86_64-pc-windows-msvc`), Windows 10/11 e, para o instalador, NSIS 3 (`winget install NSIS.NSIS`).

```powershell
powershell -ExecutionPolicy Bypass -File scripts\build.ps1
# → target\release\bundle\BuscaUltra_1.0.0_x64-setup.exe
```

Desenvolvimento (sem instalar o serviço):

```powershell
# terminal 1 — serviço em primeiro plano (sem admin usa varredura em vez da MFT)
$env:BUSCAULTRA_DATA = "$PWD\target\dev-data"; cargo run -p buscaultra-service -- console
# terminal 2 — interface
cargo run -p buscaultra
```

Execute `cargo test --workspace --locked` para testar o núcleo, o pipe e a CLI. O teste do leitor de MFT usa uma imagem NTFS real criada por `scripts/mk-ntfs-image.sh` (WSL + ntfs-3g). Sem a imagem, esse teste é pulado.

## Segurança

- O serviço roda como SYSTEM, mas o pipe aceita apenas usuários autenticados locais (conexões remotas são rejeitadas).
- Para alterar a configuração do índice ou reindexar, saia do BuscaUltra pela bandeja e abra o aplicativo como administrador. Atualize aplicativo, CLI e serviço juntos ao instalar uma nova versão.
- Ações sobre arquivos (abrir, excluir, renomear, copiar) são executadas pelo aplicativo com as permissões do usuário logado.
- `content:` lê arquivos **personificando o usuário do pipe**, então ninguém lê conteúdo de arquivos aos quais não tem acesso.
- Como no Everything, **nomes** de arquivos de todo o volume ficam visíveis para qualquer usuário local.

## Licença

MIT
