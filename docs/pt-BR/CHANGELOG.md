# Changelog (pt-BR)

Versão em português do [CHANGELOG.md](../../CHANGELOG.md), que é a referência. As versões anteriores estão só no arquivo principal.

## [Unreleased]

### Adicionado
- **Sensores** (Desempenho, seção da CPU): temperatura por núcleo e do pacote, potência, clock e rotação das ventoinhas. O serviço lê pelo driver PawnIO, cujos módulos vêm embutidos e são conferidos por SHA-256. Sem o driver, os valores aparecem como `—`. Ainda não validado em hardware real.
- **Rede por processo** (Processos, coluna Rede): taxas por processo, lidas pelo serviço via ETW ou medidas localmente quando o app roda elevado. Ainda não validado contra uma sessão ETW real.
- **Página Sistema** (Configurações): estado do serviço, instalação do driver PawnIO, substituição do Gerenciador de Tarefas e início como administrador sem UAC.
- **Executar nova tarefa**: executa um programa, pasta, documento ou endereço, opcionalmente como administrador, e guarda os últimos 10 itens.
- **Editor do atalho de tarefas** nas Configurações (padrão Ctrl+Alt+Esc).

### Alterado
- O instalador não copia mais os módulos `.bin` do PawnIO soltos; eles ficam embutidos no serviço. As licenças do PawnIO e dos layouts de CPU continuam instaladas.

## [2.0.0] - 2026-12-04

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
