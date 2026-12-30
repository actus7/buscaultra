🇺🇸 [Read in English](../ARCHITECTURE.md)

# Arquitetura

## Visão geral

Executáveis principais:

1. **`buscaultra-service.exe`**: serviço Windows (LocalSystem). Mantém o índice em memória, responde buscas e executa as operações privilegiadas do gerenciador de tarefas.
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
- A cada 400 ms lê o journal (`FSCTL_READ_USN_JOURNAL`), aplica criações/renomeações/exclusões e atualiza tamanho/datas com `stat` dos itens alterados. O `stat` roda sem a trava do volume. Gravações e leituras longas (ordem por nome, totais do Espaço) se revezam em `Index::exclusive`, para um gravador na fila do `RwLock` não barrar as buscas.
- Qualquer falha do journal depois da leitura relê a MFT. Se o volume não abrir, o serviço tenta mais duas vezes (depois de 1 s e 2 s) e então usa a varredura, tentando voltar à MFT a cada 10 minutos.
- **Ejeção** (`service/src/removal.rs`): uma janela oculta registra cada unidade fora a do sistema. No aviso de remoção ou de travamento do volume, o serviço para a thread da unidade e fecha seus handles; se a ejeção falhar, volta a indexar.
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

As ferramentas do MCP rodam dentro do `bu.exe`, como o usuário que abriu o agente. Consultas respondem direto. **Ações** (`cli/src/tools/actions*`) só executam por `tools/access.rs::guarded`:

1. O `bu.exe` valida o pedido e resolve o alvo (caminho conferido por `sys::protect`, PID com horário de criação), e abre um `AccessOpen` no serviço com esse alvo em JSON.
2. O serviço (`service/src/agent_access.rs`) aplica o nível do agente. Em "confirmar", o pedido entra numa fila em memória (5 minutos de validade) e o `bu.exe` chama `BuscaUltra.exe --approvals`, que mostra a janela (`gui/src/app/approvals.rs`). Só a interface instalada ao lado do serviço pode decidir ou mudar níveis.
3. Aprovado, o `bu.exe` confere o alvo de novo, executa com os direitos do usuário e recorre ao serviço quando o Windows nega o acesso. O desfecho vai para `access.log`.

Sem serviço, ou com um serviço antigo, a ação é negada. As ferramentas de código funcionam assim:

1. **Projeto.** A pasta que o agente informa é resolvida até a raiz do repositório (a pasta com `.git`). Os `.gitignore` são achados pelo índice de nomes (sem varrer pastas) e casados com o crate `ignore` (do ripgrep), sem diferenciar maiúsculas, como no Windows. As pastas ignoradas mais altas viram exclusões `!"pasta\"` na própria consulta, então o serviço nunca devolve `target\` ou `node_modules\`. O projeto aberto é reaproveitado por 30 segundos, porque agentes fazem várias chamadas seguidas.
2. **Candidatos.** Um nome vira `content:"nome"` numa busca comum: o índice de conteúdo (trigramas) reduz o projeto aos poucos arquivos que podem contê-lo, e o serviço confirma lendo-os com as permissões de quem buscou.
3. **Análise.** Só esses arquivos são lidos (`grep::read_text`: UTF-8/UTF-16, binários e minificados ficam de fora) e analisados com tree-sitter, em paralelo. As definições vêm do `tags.scm` de cada gramática (o mesmo da navegação de código do GitHub). As referências são todas as ocorrências da palavra inteira que a árvore sintática diz serem código, e não comentário ou texto. A árvore também separa chamadas de outros usos (`a::f()`, `obj.f()`, `new F()`) e acha a função que contém cada uma.
4. **Impacto.** O `impact` repete a busca de referências a partir das funções que contêm cada uso. Um método só é seguido em arquivos que também citam a classe dele, o que corta a maior parte dos homônimos. A ligação é por nome, sem resolver tipos.

Linguagens: Rust, TypeScript, TSX, JavaScript, Python, C#, Go e Java. Os demais arquivos de texto (Markdown, JSON, YAML, TOML…) entram em `find_references` e `grep` como linhas simples.

## Espaço em disco (`core::space`, `service::space`, `gui::treemap`)

1. **Totais.** O índice só guarda o pai de cada entrada. Arquivos esparsos e compactados contam os bytes que ocupam (`Volume::on_disk`, lido da MFT e atualizado pelo USN), guardados à parte para a `Entry` continuar com 48 bytes. O `Sizes::build` calcula a profundidade de cada entrada (com memo), percorre as entradas da mais funda para a mais rasa somando cada uma no pai e monta os filhos de cada pasta num vetor CSR ordenado por tamanho (uma ordenação paralela de pares `(pai, tamanho)`). A categoria de cada arquivo (vídeo, imagem, compactado, sistema…) é calculada uma vez, em paralelo. Cerca de 0,4 s para 6,8 milhões de entradas; o resultado fica em cache por volume, é refeito no máximo a cada 2 s enquanto o índice muda e é descartado depois de 5 minutos sem uso.
2. **Pedido.** O `Request::Space { path, budget }` responde com a árvore abaixo de uma pasta, expandindo sempre a maior pasta ainda fechada (fila de prioridade) até `budget` nós (20 mil). O que não cabe vira um nó "N itens menores". Os totais exatos por categoria vêm junto.
3. **Treemap.** A interface distribui a árvore com o algoritmo *squarified* (Bruls, Huizing e van Wijk) e aplica o relevo de *cushion treemaps* (van Wijk e van de Wetering): cada nível soma uma parábola em x e em y, e cada pixel é iluminado por uma luz oblíqua. A imagem é calculada na CPU só quando os dados ou o tamanho mudam e exibida como textura; rótulos, destaque do mouse e seleção são desenhados por cima.
4. **Ao vivo.** No modo Espaço, quando a consulta de status traz uma `generation` nova, a interface pede de novo (no máximo a cada 2 s), mantendo a pasta, a seleção e a árvore aberta.

## Gerenciador de tarefas (`crates/sys`, `crates/view`)

- **`sys`** lê o sistema e executa as ações, sem interface. Uma thread de coleta tira fotografias de CPU, memória, discos, rede, GPUs, NPU, bateria e processos. A cadência segue a aba visível; as regras continuam rodando com a aba oculta. Módulos: `process` (modelo, identidade, coleta, taxas de E/S, rede por processo), `hardware` (topologia de CPU, memória, disco, GPU, NVML carregado em tempo de execução de `System32`, bateria), `connections`, `services`, `startup`, `filelock`, `history` e `actions`.
- **`view`** tem lógica pura, sem chamadas ao Windows: formatação, modelo de processos (agrupa em aplicativos, segundo plano e Windows; árvore por PPID com proteção contra ciclos; visões por usuário; ordenação em ordem natural; seleção por `ProcessKey`, não por índice de linha) e agrupamento de conexões. Testado sem sistema real.
- **Identidade do processo.** Cada ação leva `ProcessRef { pid, birth }`. A ação abre o processo e confere o horário de início; um PID reutilizado devolve `Changed` em vez de agir no processo errado. Processos críticos, PID 0 e 4 e o próprio aplicativo são recusados (`Refused`).
- **Regras** (`rules.json`) aplicam prioridade e modo de eficiência a processos pelo nome. A coleta as aplica a cada ciclo.
- **Histórico.** Um arquivo por dia na pasta de dados, com recuperação de final corrompido. A cada 5 s o registro guarda CPU, memória, disco, rede, GPU e os processos mais pesados. Resumos por minuto substituem as amostras detalhadas após 7 dias; os limites de 30 dias e 2 GiB são aplicados.

## Serviço privilegiado (`crates/service`, `crates/core/src/privileged.rs`)

O mesmo serviço também executa as operações do gerenciador de tarefas (versão de protocolo 2).

- **Autorização.** O pipe confere o cliente por representação: um administrador elevado ou a conta que instalou o serviço. O cliente confere o PID do servidor antes de enviar requisições.
- **Chamadas.** As ativações do Gerenciador de Tarefas vão ao serviço por `call_action` (`gui/src/service/action.rs`), só por uma conexão cujo PID do servidor foi conferido pelo SCM. As chamadas rodam fora da thread da interface.
- **Operações** (`service/src/ops.rs`): encerrar processo ou árvore, prioridade, modo de eficiência, suspender, regras, controle e tipo de inicialização de serviços, fechar conexão TCP, modelo, temperatura e saúde de disco, itens de inicialização da máquina, busca de handles para "quem está usando" e estado dos sensores, estado e instalação do driver e a fotografia da rede por processo. A rede usa uma sessão ETW global, que o serviço fecha quando a concessão vence (`service/src/network.rs`). Ainda não foi validada contra uma sessão ETW real.
- **Exclusão forçada** (`service/src/force_delete.rs`). Resolve primeiro o caminho real (`..`, nomes curtos e junctions), recusa pastas protegidas antes e depois de resolver, e mantém cada pasta aberta sem permitir exclusão para ninguém trocá-la por um link. Ordem: fechar os handles (ou encerrar os donos), exclusão POSIX, tomar posse e tentar de novo, agendar para o reinício. Links saem sem tocar no destino. Não há desfazer.
- **Drivers de hardware** (`service/src/driver/`). Os seis módulos PawnIO ficam embutidos no binário do serviço (`include_bytes!`). O SHA-256 de cada um é conferido com `manifest.json` antes de cada carga. `DriverInstall` roda só depois de o usuário clicar no botão da página Sistema, com aviso antes. Ele baixa o instalador de uma URL HTTPS fixa com `curl.exe`, confere tamanho e SHA-256 de `installer.json` e executa `-install -silent` em uma pasta nova dentro da pasta de dados do serviço (protegida para SYSTEM e Administradores), removida depois. Enquanto dura a verificação e a execução, o instalador fica aberto só para leitura. Nem o script do instalador nem os testes instalam o driver.
- **Sensores** (`service/src/sensors/`). Identidade da CPU por CPUID, temperaturas por núcleo e do pacote (DTS Intel, Tctl AMD via SMN), potência (RAPL), clock, ventoinhas (formato de 13 bits) e Nuvoton NCT67xx pelo LpcIO. As leituras são guardadas em cache (mínimo de 500 ms, TTL de 3 s). O leitor é solto após 65 s sem pedidos. O driver da placa só altera seletores de banco e a trava de E/S, e nunca mexe no PWM.
- **Substituição do Gerenciador de Tarefas.** Substituição opcional do `taskmgr.exe` por IFEO, com restauração registrada em diário (`buscaultra-taskmgr-recover.exe`). A inicialização como administrador usa uma tarefa agendada por conta. As duas são opcionais, nas configurações.

## Interface (`crates/gui`)

egui/eframe (OpenGL, backend `glow`), chamando o serviço e o shell diretamente, sem ponte de IPC.

Abas: Busca, Espaço, Processos, Desempenho, Histórico, Conexões, Serviços e Inicialização. Cada aba é um módulo em `crates/gui/src/app/` (por exemplo `processes`, `performance`, `history`, `connections`, `services`, `startup`). `--tab <nome>` abre uma aba direto. Ctrl+1..8 alternam as abas. A caixa de busca do topo filtra todas as abas. Busca, Processos, Conexões, Serviços e Inicialização exportam para CSV.

- **Desempenho e processos.** A aba Desempenho mostra a seção "Sensores" no painel da CPU, atualizada a cada 2 s por `SensorFeed`, só com essa aba aberta. A aba Processos preenche a coluna Rede com `NetFeed` (`processes/net_data.rs`), que pede ao serviço ou, com o app elevado, mede localmente. Sem dado, a coluna mostra `—`.
- **Sistema (Configurações).** A página Sistema mostra o estado do serviço (em execução, versão, protocolo, autorização desta conta), o estado do driver PawnIO com "Instalar PawnIO…", a substituição do Gerenciador de Tarefas e "Iniciar como administrador sem UAC". O diálogo Executar nova tarefa guarda um histórico de até 10 itens e pode executar como administrador.
- **Shell.** `shell/` reúne o ícone da bandeja (CPU ao vivo), os monitores de área de trabalho e de barra (nunca roubam o foco) e o atalho Ctrl+Alt+Esc, que mostra ou oculta a janela.

- **Lista:** própria e virtualizada. A posição de rolagem fica em linhas `f64`, porque `f32` perde precisão com milhões de linhas. Páginas de 200 linhas são pedidas sob demanda a uma thread de trabalho, que descarta respostas antigas e coalesce buscas (`service.rs`, `results.rs`, `list.rs`).
- **Ícones e miniaturas:** ícones do shell em lote (`SHGetFileInfo`); miniaturas via `IShellItemImageFactory`, as mesmas do Explorer. Ambos carregam em threads e chegam como texturas RGBA.
- **Status:** a interface consulta o status a cada 1,5 s, só com a janela visível, e atualiza os resultados quando o índice muda.
- **Sistema:** bandeja (`tray-icon`), atalho global (`global-hotkey`) e arrastar para o Explorer (`drag`).
- **Instância única:** o pipe local `\\.\pipe\BuscaUltra-ui-<sessão>` faz a trava (`FILE_FLAG_FIRST_PIPE_INSTANCE`) e repassa `--folder`/`--search` de novas execuções.
- **Preferências:** ficam em `%APPDATA%\BuscaUltra\prefs.json`. "Iniciar com o Windows" usa `HKCU\…\Run` com `--hidden`.
- **Verificação de atualização (`update.rs`):** consulta a última release no GitHub cerca de 10 s após a abertura e depois a cada 30 minutos, pelo `curl.exe` do Windows. Se a versão for mais nova, a interface mostra o botão Atualizar. Ao clicar, ele baixa o instalador `*_x64-setup.exe` do `github.com`, confere o tamanho e o SHA-256 com o `SHA256SUMS.txt` da release, mantém o arquivo aberto sem permitir escrita nem exclusão e o executa elevado com `/S /RELAUNCH` (instalação silenciosa, e o app reabre). Nada é instalado sem o clique.

## Configuração e segurança

- Configuração do serviço: `%ProgramData%\BuscaUltra\config.json`. Ela é global. Só clientes elevados podem alterá-la ou pedir reindexação (`SetConfig`, `Rescan`).
- A pasta de dados do serviço precisa pertencer a SYSTEM ou Administradores e não pode ser um ponto de reparse.
- Os clientes conferem o proprietário do pipe antes de enviar requisições.

## Limites conhecidos e próximos passos

- Hard links: apenas um nome por registro da MFT é indexado.
- Consultas que retornam o índice inteiro ordenam milhões de itens. Buscas reaproveitam a ordem por nome enquanto ela corresponde à geração do índice.
- Tamanho de pastas não é calculado.
- Os sensores estão implementados, mas não foram validados em hardware real. Sem o driver PawnIO, todos os valores aparecem como `—`. O clock AMD é `None` (não há tabelas PPT por modelo). O clock Intel é aproximado (razão de `PERF_STATUS`, sem APERF/MPERF). Só o grupo 0 de processadores é lido (até 64 lógicos). Não há leitura da iGPU por MCHBAR. Não há trava `Global\Access_PCI` para o acesso SMN concorrente.
- A rede por processo usa só o PID como chave (`ProcessNetwork` não tem horário de início no protocolo). Os contadores são deltas, então um PID reaproveitado não herda tráfego antigo. Não foi validada contra ETW real.
- A classificação de núcleos P/E depende de dados de topologia que nem toda máquina fornece; sem eles, todos os núcleos são de um tipo.
- O índice de nomes é reconstruído quando o serviço inicia (a leitura da MFT leva poucos segundos); ele não fica em disco. Só o índice de conteúdo é persistido.
