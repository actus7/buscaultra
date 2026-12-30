# Changelog (pt-BR)

Versão em português do [CHANGELOG.md](../../CHANGELOG.md), que é a referência. As versões anteriores estão só no arquivo principal.

## [2.2.0] - 2026-12-30

### Adicionado
- MCP: `disk_usage` mostra o tamanho de cada pasta de uma unidade ou pasta, sem varrer o disco. `find_junk` aponta o que costuma só ocupar espaço: o que dá para recriar (`target` do Rust, `node_modules`, caches de pacotes), o que pede uma olhada antes (temporários, Lixeira, caches de navegador) e os maiores arquivos. As duas só leem; nada é apagado.
- MCP: os agentes agora usam o aplicativo inteiro. Consultas novas: processos, desempenho (agora e histórico), conexões, serviços, itens de inicialização, quem está usando um arquivo, arquivos repetidos, configurações do aplicativo e registro de ações. Ações novas: excluir, forçar exclusão, mover, copiar, renomear, criar pasta, abrir, encerrar e ajustar processos, regras de processo, despejo de memória, executar programa, serviços, conexões, itens de inicialização, configuração do índice e recursos do BuscaUltra.
- **Nível de permissão por agente** (Configurações › Agentes de IA): só leitura, confirmar cada ação (padrão) ou acesso total. Em "confirmar", uma janela mostra o pedido completo e espera a sua decisão. Toda ação fica no registro.
- Saúde do disco (Desempenho, página do disco): estado e desgaste informados por unidades NVMe, e previsão de falha em SATA.

### Alterado
- O modo Espaço conta o que os arquivos esparsos e compactados ocupam de verdade, não o tamanho declarado. Em pastas indexadas por varredura, e não pela MFT, ainda vale o declarado.
- Atualizar não encerra mais as sessões MCP dos agentes de IA: o `bu.exe` em uso é posto de lado e a sessão seguinte abre o novo.
- A conta que instalou o BuscaUltra muda a configuração do índice e reindexa sem reabrir o app como administrador.

### Corrigido
- A busca não trava mais enquanto muitos arquivos mudam de uma vez (compilações, extrações, exclusões em massa): tamanhos e datas são lidos do disco sem prender o índice, e cálculos longos não fazem mais as buscas novas esperarem.
- Pendrives podem ser ejetados: o serviço solta a unidade quando o Windows pede e volta a indexá-la se a remoção falhar. Ainda não validado com um pendrive físico.
- Uma falha no USN Journal não deixa mais a unidade na varredura lenta: a MFT é lida de novo, e uma unidade que caiu nesse modo volta sozinha.
- O modelo do disco não mostra mais um `(` solto quando a unidade não informa o fabricante.
- Pastas indexadas por varredura (rede, unidades que não são NTFS) não seguram mais as buscas enquanto as mudanças são lidas do disco.
- Listagens longas no `bu` e exportações não falham mais quando um arquivo é apagado no meio.
- O instalador espera o serviço antigo encerrar de fato antes de substituí-lo. A atualização podia misturar programas antigos e novos e deixar o serviço parado.

## [2.1.0] - 2026-12-23

Primeira versão pública da linha 2.x. Para quem vem da 1.3.1, inclui também tudo o que está em 2.0.0, abaixo: o BuscaUltra agora é gerenciador de tarefas além de buscador.

### Adicionado
- **Forçar exclusão**: quando um arquivo ou pasta está em uso ou sem permissão, o BuscaUltra mostra quem o segura e oferece excluir para sempre, encerrando ou não esses processos. O que ainda não sair fica agendado para o próximo reinício. Pastas do Windows, de programas, de perfis e de inicialização são recusadas.
- **Excluir permanentemente** nos menus de contexto da Busca e do Espaço.
- **Conexões**: colunas separadas de Envio e Recebimento, e uma linha que alterna entre os apps com mais tráfego.
- **Ordenação por várias colunas** em todas as tabelas, e detalhes de Processos num painel abaixo da tabela.
- **Sensores** (Desempenho, seção da CPU): temperatura por núcleo e do pacote, potência, clock e rotação das ventoinhas. O serviço lê pelo driver PawnIO, cujos módulos vêm embutidos e são conferidos por SHA-256. Sem o driver, os valores aparecem como `—`. Ainda não validado em hardware real.
- **Rede por processo** (Processos, coluna Rede): taxas por processo, lidas pelo serviço via ETW ou medidas localmente quando o app roda elevado. Ainda não validado contra uma sessão ETW real.
- **Página Sistema** (Configurações): estado do serviço, instalação do driver PawnIO, substituição do Gerenciador de Tarefas e início como administrador sem UAC.
- **Executar nova tarefa**: executa um programa, pasta, documento ou endereço, opcionalmente como administrador, e guarda os últimos 10 itens.
- **Editor do atalho de tarefas** nas Configurações (padrão Ctrl+Alt+Esc).

### Alterado
- As janelas de diálogo seguem um só padrão, com barra de título fixa e botões sempre visíveis.
- O instalador não copia mais os módulos `.bin` do PawnIO soltos; eles ficam embutidos no serviço. A licença do PawnIO continua instalada.

### Corrigido
- A sondagem das ventoinhas lê o ID do chip antes de escrever qualquer coisa. Alguns chips ITE podem travar o computador ao entrar ou sair do modo de configuração. Uma sondagem que não volta não é repetida pela mesma versão.

### Segurança
- O atualizador confere o SHA-256 do instalador com o `SHA256SUMS.txt` da release e mantém o arquivo travado até executá-lo. Antes, conferia só o tamanho.

## [2.0.0] - 2026-12-04

Não foi publicada separadamente; faz parte da 2.1.0.

O BuscaUltra passa a ser também um gerenciador de tarefas. O Argus (AGPL-3.0) foi usado como referência para os recursos de processos, desempenho, histórico e serviços; veja `NOTICE`.

### Adicionado
- **Abas**: Busca, Espaço, Processos, Desempenho, Histórico, Conexões, Serviços e Inicialização substituem a antiga troca Nome/Conteúdo/Espaço. `--tab <nome>` abre uma aba direto; Ctrl+1..8 alternam entre elas. As preferências antigas migram sozinhas.
- **Processos**: lista ao vivo agrupada em aplicativos, segundo plano e Windows, com visões em árvore, lista e por usuário, filtro, ordenação, painel de detalhes e ícones com nome amigável. Ações: encerrar processo ou árvore, prioridade, modo de eficiência, suspender e retomar, despejo de memória e regras persistentes. Cada ação confere PID e horário de início e recusa processos críticos. Resultados da busca podem levar ao processo em execução.
- **Desempenho**: CPU (grade por núcleo com núcleos P e E, velocidades), memória, discos, adaptadores de rede, GPUs, NPU e bateria, com gráficos ao vivo e barra lateral de dispositivos. Discos em repouso e GPUs em suspensão não são consultados.
- **Histórico**: CPU, memória, disco, rede, GPU e os processos mais pesados são gravados a cada 5 segundos, um arquivo por dia. A aba mostra qualquer intervalo. Retenção de 30 dias e 2 GiB, com resumos por minuto depois de 7 dias.
- **Conexões**: endpoints TCP e UDP por processo, com opção de fechar uma conexão TCP.
- **Serviços**: iniciar, parar, reiniciar e mudar o tipo de inicialização. Sem privilégio de administrador, a aba pede para reabrir como administrador.
- **Inicialização**: chaves Run, pastas de Inicialização e tarefas de logon agendadas, ligadas e desligadas como o Windows faz.
- **Quem está usando**: encontra os processos que seguram um arquivo ou pasta, a partir da Busca e do Espaço.
- **Bandeja e monitores**: o ícone da bandeja mostra a CPU ao vivo. Ctrl+Alt+Esc mostra ou oculta a janela. Os monitores opcionais de área de trabalho e de barra nunca roubam o foco.
- **Exportação**: CSV na Busca, Processos, Conexões, Serviços e Inicialização.
- **Serviço privilegiado**: um só serviço executa o índice de busca e as operações do gerenciador de tarefas. Administradores e a conta que instalou o serviço são autorizados por representação; o cliente confere o PID do servidor.
- **CLI**: `bu ps [filtro]`, `bu kill <pid|nome> [--tree]` e `bu who`.
- Arraste um arquivo para a janela para buscá-lo.

### Alterado
- O protocolo do pipe tem handshake `Hello` e está na versão 2. Clientes e serviços antigos continuam funcionando; a interface usa operações locais quando o serviço está indisponível ou é antigo.
- Botões de perigo mais legíveis.
- Preferências são gravadas com BOM.

### Corrigido
- O monitor de área de trabalho não trava mais.
- Leituras de 7 e 30 dias do histórico usam os resumos por minuto.

### Limites conhecidos
- Sensores de hardware (temperatura, potência, clock e rotação das ventoinhas da CPU) dependem do driver PawnIO, que só é instalado com aprovação explícita. A aba Sistema ainda não mostra leituras de sensores.
- A rede por processo (ETW) ainda não está ligada ao serviço; por isso a coluna mostra travessão.
- A classificação de núcleos P/E depende de dados de topologia que nem toda máquina fornece; nesse caso todos os núcleos aparecem como um só tipo.
