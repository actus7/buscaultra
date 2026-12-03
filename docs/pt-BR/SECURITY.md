🇺🇸 [Read in English](../../SECURITY.md)

# Política de segurança

## Versões suportadas

Só a versão mais recente recebe correções de segurança.

| Versão | Suporte        |
| ------ | -------------- |
| 1.1.x  | Sim            |
| < 1.1  | Não            |

Se você usa uma versão anterior, atualize para a mais recente antes de reportar um problema. Ele pode já estar corrigido.

## Como reportar uma vulnerabilidade

Não abra issue pública para vulnerabilidades. Use o relato privado do GitHub:

1. Acesse a aba **Security** do repositório.
2. Clique em **Report a vulnerability**.
3. Ou abra diretamente: <https://github.com/actus7/buscaultra/security/advisories/new>

Descreva o problema, como reproduzi-lo, o impacto que você imagina e a versão testada. Um proof of concept ajuda, mas não é obrigatório.

## Prazos

Este é um projeto mantido por uma pessoa, então os prazos são de esforço razoável, não garantias:

- **Confirmação de recebimento**: em até 7 dias.
- **Avaliação inicial** (se o problema é real e em escopo): em até 14 dias após a confirmação.
- **Correção e publicação**: depende da gravidade e da complexidade. Problemas críticos têm prioridade.

Você será informado em cada etapa. Se ficar sem resposta por mais de 14 dias após a confirmação, pode mencionar isso no próprio advisory.

Quando a correção for publicada, o advisory é divulgado e, se você quiser, seu nome aparece como quem reportou. Pedimos que você aguarde a divulgação antes de publicar detalhes.

## Escopo

Estão no escopo:

- **Serviço do Windows (`crates/service`)**: roda como SYSTEM e expõe um named pipe local, `\\.\pipe\buscaultra`, disponível apenas para usuários autenticados localmente. Problemas que permitam a um usuário comum elevar privilégios, contornar a checagem de autenticação do pipe ou executar ações que não deveria são críticos.
- **Leitura de conteúdo (`crates/content`)**: a funcionalidade `content:` lê arquivos personificando o cliente do pipe. Problemas que permitam ler arquivos fora das permissões do usuário que fez a consulta são críticos.
- **Instalador NSIS (`installer/`)**: problemas de integridade, de elevação de privilégio durante a instalação ou de caminhos inseguros.
- **Atualização automática (`crates/gui/src/update.rs`)**: consulta as releases deste repositório no GitHub por HTTPS e executa o instalador baixado. Problemas que permitam trocar o instalador ou o endereço de download são críticos.
- **Servidor MCP (`bu.exe`, modo stdio)**: entradas que possam levar a execução de comandos, leitura ou escrita fora do escopo pedido, ou vazamento de dados para terceiros.
- **Dependências**: vulnerabilidades em dependências só são relevantes se o BuscaUltra as expõe de fato.

## Fora do escopo

- Problemas que exigem que o atacante já tenha privilégios de administrador ou acesso físico à máquina, sem que o BuscaUltra amplie esse acesso.
- Resultados de busca que mostram arquivos que o próprio usuário já pode ver.
- Falhas de configuração do próprio Windows, do NTFS ou de outro software.
- Relatórios automáticos de ferramentas de varredura sem prova de impacto real.
- Ausência de cabeçalhos ou de medidas de endurecimento sem consequência prática (o BuscaUltra não é um site).
- Engenharia social e ataques que dependem de enganar pessoas.

Em dúvida sobre se algo está no escopo, reporte mesmo assim pelo canal privado.
