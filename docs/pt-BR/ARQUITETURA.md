🇺🇸 [Read in English](../ARCHITECTURE.md)

# Arquitetura

## Visão geral

Três executáveis:

1. **`buscaultra-service.exe`**: serviço Windows (LocalSystem). Mantém o índice em memória e responde buscas.
2. **`BuscaUltra.exe`**: aplicativo egui/eframe sem privilégios, 100% Rust (sem WebView). Interface, bandeja, atalho global e ações sobre arquivos.
3. **`bu.exe`**: cliente de linha de comando. `bu mcp` executa um servidor MCP para agentes de IA, com busca de arquivos e navegação de código.

Clientes e serviço conversam pelo named pipe `\\.\pipe\buscaultra` (JSON com prefixo de tamanho u32, ver `crates/core/src/protocol.rs`).

## Índice de nomes (`core::index`)

- Um `Volume` por unidade/pasta; cada um é uma tabela plana de `Entry` (48 bytes: pai, offsets do nome, atributos, tamanho, datas).
- Em volumes NTFS **o índice na tabela é o número do registro da MFT**, então eventos do USN Journal (que trazem o FRN) são aplicados em O(1), sem tabela hash.
- Nomes ficam numa arena (`String` única). A versão minúscula só é gravada separadamente quando difere do original. A arena é compactada quando o lixo chega a pelo menos 1 MiB e a metade da arena.
- `DirCache`: caminhos minúsculos de todas as pastas, calculados preguiçosamente e invalidados quando alguma pasta muda. Serve para buscas por caminho, `parent:`, `depth:`, ordenação por pasta e exclusões.
- Exclusões (pastas, ocultos, sistema) são aplicadas na hora da busca: mudar a configuração não exige reindexar.

## Leitura da MFT (`core::mft`)

1. Lê o setor de boot (`\\.\C:`): tamanho de cluster, de registro e LCN da `$MFT`.
2. Lê o registro 0 (`$MFT`) e decodifica os *data runs* do seu atributo `$DATA`: é ali que estão todos os registros.
3. Lê os runs em blocos de 8 MB; cada bloco é processado em paralelo (rayon): fixups (update sequence array), `$STANDARD_INFORMATION` (datas/atributos), `$FILE_NAME` (nome/pai, preferindo o nome longo ao 8.3) e `$DATA` (tamanho).
4. Registros de extensão (atributos que não couberam no registro base) são mesclados no registro base.
5. Remove metadados do NTFS (registros < 24) e tudo que não alcança a raiz (`$Extend\…`).

O parser trabalha sobre qualquer `Read + Seek`, por isso é testado com uma imagem NTFS real gerada no WSL (`scripts/mk-ntfs-image.sh`).

## Tempo real (`core::usn`, `service::manager`)

- Antes de ler a MFT, o serviço anota o próximo USN; depois lê o journal a partir dali, então nada que mude durante a leitura se perde.
- A cada 400 ms lê o journal (`FSCTL_READ_USN_JOURNAL`), aplica criações/renomeações/exclusões e atualiza tamanho/datas com `stat` dos itens alterados.
- Journal recriado ou registros descartados → reindexa o volume. Se a MFT ou o journal estiver indisponível, o serviço tenta monitorar o volume por varredura.
- Volumes não NTFS (FAT/exFAT), pastas extras e o modo sem administrador usam varredura paralela (`core::walker`) + monitoramento de arquivos pelo crate `notify` (`ReadDirectoryChangesW` no Windows).
- A cada 4 s o serviço reavalia as unidades (pendrives entrando/saindo, mudanças de configuração).

## Índice de conteúdo (`crates/content`, `service::content`)

- Índice de trigramas do texto normalizado dos arquivos (minúsculas, sem acentos). As postings são Roaring bitmaps, guardadas em segmentos imutáveis no disco, em `%ProgramData%\BuscaUltra\content`. Os segmentos são mapeados em memória.
- Ele só propõe candidatos (um superconjunto). A confirmação é a leitura do arquivo, com as permissões de quem buscou.
- Só são indexados arquivos de até 1 MiB. Binários, arquivos criptografados, arquivos offline ou só na nuvem (`ATTR_DONT_OPEN`) e texto minificado são ignorados.
- Só volumes lidos pela MFT são cobertos. O serviço reconcilia o índice ao montar o volume e o mantém pelo USN Journal. As gravações são agrupadas em lotes e descarregadas periodicamente.

## Busca (`core::query`, `core::search`)

1. `query::parse` transforma o texto em árvore (`And`/`Or`/`Not`/`Leaf`), aplicando modificadores e funções.
2. A função privada `compile`, em `core::search`, gera o *matcher*: substring com `memchr::memmem` (SIMD), regex para curingas/`ww:`/`regex:`, comparações numéricas para tamanho/datas.
3. Todas as entradas de todos os volumes são filtradas em paralelo (rayon).
4. `content:` é aplicado por último (só nos candidatos), lendo os arquivos personificando o cliente do pipe, então as permissões são as de quem buscou.
5. `dupe:` agrupa por nome; depois ordena em paralelo (ordem natural para nomes).
6. O serviço guarda o último resultado por conexão e devolve um identificador para as páginas seguintes. A interface refaz a busca se a conexão ou a geração do índice mudar. A CLI e a exportação informam a interrupção se o índice mudar durante a leitura das páginas.

## Navegação de código (`crates/code`, `cli::tools`)

As ferramentas de código do MCP rodam dentro do `bu.exe`, como o usuário que abriu o agente; o serviço e o protocolo IPC não mudam.

1. **Projeto.** A pasta que o agente informa é resolvida até a raiz do repositório (a pasta com `.git`). Os `.gitignore` são achados pelo índice de nomes (sem varrer pastas) e casados com o crate `ignore` (do ripgrep), sem diferenciar maiúsculas, como no Windows. As pastas ignoradas mais altas viram exclusões `!"pasta\"` na própria consulta, então o serviço nunca devolve `target\` ou `node_modules\`. O projeto aberto é reaproveitado por 30 segundos, porque agentes fazem várias chamadas seguidas.
2. **Candidatos.** Um nome vira `content:"nome"` numa busca comum: o índice de conteúdo (trigramas) reduz o projeto aos poucos arquivos que podem contê-lo, e o serviço confirma lendo-os com as permissões de quem buscou.
3. **Análise.** Só esses arquivos são lidos (`grep::read_text`: UTF-8/UTF-16, binários e minificados ficam de fora) e analisados com tree-sitter, em paralelo. As definições vêm do `tags.scm` de cada gramática (o mesmo da navegação de código do GitHub). As referências são todas as ocorrências da palavra inteira que a árvore sintática diz serem código, e não comentário ou texto. A árvore também separa chamadas de outros usos (`a::f()`, `obj.f()`, `new F()`) e acha a função que contém cada uma.
4. **Impacto.** O `impact` repete a busca de referências a partir das funções que contêm cada uso. Um método só é seguido em arquivos que também citam a classe dele, o que corta a maior parte dos homônimos. A ligação é por nome, sem resolver tipos.

Linguagens: Rust, TypeScript, TSX, JavaScript, Python, C#, Go e Java. Os demais arquivos de texto (Markdown, JSON, YAML, TOML…) entram em `find_references` e `grep` como linhas simples.

## Espaço em disco (`core::space`, `service::space`, `gui::treemap`)

1. **Totais.** O índice só guarda o pai de cada entrada. O `Sizes::build` calcula a profundidade de cada entrada (com memo), percorre as entradas da mais funda para a mais rasa somando cada uma no pai e monta os filhos de cada pasta num vetor CSR ordenado por tamanho (uma ordenação paralela de pares `(pai, tamanho)`). A categoria de cada arquivo (vídeo, imagem, compactado, sistema…) é calculada uma vez, em paralelo. Cerca de 0,4 s para 6,8 milhões de entradas; o resultado fica em cache por volume, é refeito no máximo a cada 2 s enquanto o índice muda e é descartado depois de 5 minutos sem uso.
2. **Pedido.** O `Request::Space { path, budget }` responde com a árvore abaixo de uma pasta, expandindo sempre a maior pasta ainda fechada (fila de prioridade) até `budget` nós (20 mil). O que não cabe vira um nó "N itens menores". Os totais exatos por categoria vêm junto.
3. **Treemap.** A interface distribui a árvore com o algoritmo *squarified* (Bruls, Huizing e van Wijk) e aplica o relevo de *cushion treemaps* (van Wijk e van de Wetering): cada nível soma uma parábola em x e em y, e cada pixel é iluminado por uma luz oblíqua. A imagem é calculada na CPU só quando os dados ou o tamanho mudam e exibida como textura; rótulos, destaque do mouse e seleção são desenhados por cima.
4. **Ao vivo.** No modo Espaço, quando a consulta de status traz uma `generation` nova, a interface pede de novo (no máximo a cada 2 s), mantendo a pasta, a seleção e a árvore aberta.

## Interface (`crates/gui`)

egui/eframe (OpenGL, backend `glow`), chamando o serviço e o shell diretamente, sem ponte de IPC.

- **Lista:** própria e virtualizada. A posição de rolagem fica em linhas `f64`, porque `f32` perde precisão com milhões de linhas. Páginas de 200 linhas são pedidas sob demanda a uma thread de trabalho, que descarta respostas antigas e coalesce buscas (`service.rs`, `results.rs`, `list.rs`).
- **Ícones e miniaturas:** ícones do shell em lote (`SHGetFileInfo`); miniaturas via `IShellItemImageFactory`, as mesmas do Explorer. Ambos carregam em threads e chegam como texturas RGBA.
- **Status:** a interface consulta o status a cada 1,5 s, só com a janela visível, e atualiza os resultados quando o índice muda.
- **Sistema:** bandeja (`tray-icon`), atalho global (`global-hotkey`) e arrastar para o Explorer (`drag`).
- **Instância única:** o pipe local `\\.\pipe\BuscaUltra-ui-<sessão>` faz a trava (`FILE_FLAG_FIRST_PIPE_INSTANCE`) e repassa `--folder`/`--search` de novas execuções.
- **Preferências:** ficam em `%APPDATA%\BuscaUltra\prefs.json`. "Iniciar com o Windows" usa `HKCU\…\Run` com `--hidden`.
- **Verificação de atualização (`update.rs`):** consulta a última release no GitHub cerca de 10 s após a abertura e depois a cada 30 minutos, pelo `curl.exe` do Windows. Se a versão for mais nova, a interface mostra o botão Atualizar. Ao clicar, ele baixa o instalador `*_x64-setup.exe` do `github.com`, confere se o tamanho bate com o anunciado pela API e o executa elevado com `/S /RELAUNCH` (instalação silenciosa, e o app reabre). Nada é instalado sem o clique.

## Configuração e segurança

- Configuração do serviço: `%ProgramData%\BuscaUltra\config.json`. Ela é global. Só clientes elevados podem alterá-la ou pedir reindexação (`SetConfig`, `Rescan`).
- A pasta de dados do serviço precisa pertencer a SYSTEM ou Administradores e não pode ser um ponto de reparse.
- Os clientes conferem o proprietário do pipe antes de enviar requisições.

## Limites conhecidos e próximos passos

- Hard links: apenas um nome por registro da MFT é indexado.
- Consultas que retornam o índice inteiro ordenam milhões de itens. Buscas reaproveitam a ordem por nome enquanto ela corresponde à geração do índice.
- Tamanho de pastas não é calculado.
- O índice de nomes é reconstruído quando o serviço inicia (a leitura da MFT leva poucos segundos); ele não fica em disco. Só o índice de conteúdo é persistido.
