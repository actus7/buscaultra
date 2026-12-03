🇺🇸 [Read in English](../../CONTRIBUTING.md)

# Como contribuir com o BuscaUltra

Obrigado por querer ajudar. Este guia explica como reportar problemas, sugerir ideias, preparar o ambiente e enviar mudanças.

O BuscaUltra é licenciado sob a [PolyForm Noncommercial 1.0.0](../../LICENSE). O código-fonte é público, mas o uso comercial não é permitido. Leia também a seção [Licença das contribuições](#licença-das-contribuições) antes de enviar código.

## Reportar um bug

1. Procure nas [issues](https://github.com/actus7/buscaultra/issues), abertas e fechadas, se alguém já reportou.
2. Abra uma [issue de bug](https://github.com/actus7/buscaultra/issues/new?template=bug_report.yml) e preencha o formulário com versão do BuscaUltra, versão do Windows, passos para reproduzir, o que era esperado e o que aconteceu. O formulário está em inglês, mas você pode preenchê-lo em português.
3. Se puder, anexe o log. Ele fica em `%ProgramData%\BuscaUltra`. Revise o conteúdo antes de anexar e remova caminhos ou nomes de arquivos pessoais, se houver.

Vulnerabilidades de segurança não vão em issue pública. Veja o [SECURITY.md](SECURITY.md).

## Sugerir uma ideia

Abra uma [solicitação de funcionalidade](https://github.com/actus7/buscaultra/issues/new?template=feature_request.yml) e descreva o problema que você quer resolver, não só a solução. Ideias pequenas e focadas têm mais chance de entrar. Mudanças grandes convêm ser discutidas em issue antes de começar a codificar.

## Preparar o ambiente

Você precisa de:

- Windows 10 ou 11, 64 bits
- Rust 1.91 ou mais novo, com o target `x86_64-pc-windows-msvc` (instale com `rustup`)
- Os componentes de build do Visual Studio (C++), exigidos pelo target MSVC

Para rodar os testes e o linter:

```powershell
cargo test --workspace --locked
cargo clippy --workspace --all-targets -- -D warnings
```

O clippy roda com `-D warnings`: qualquer aviso quebra a verificação. Corrija o aviso em vez de silenciá-lo, a menos que haja um motivo claro e comentado.

### Rodar sem instalar o serviço

O BuscaUltra normalmente roda como serviço do Windows, com acesso à MFT/USN do NTFS, o que exige privilégios elevados. Para desenvolver sem instalar nada, use o modo console com um diretório de dados próprio. Em um terminal:

```powershell
$env:BUSCAULTRA_DATA = "$PWD\target\dev-data"
cargo run -p buscaultra-service -- console
```

Em outro terminal, no mesmo repositório:

```powershell
cargo run -p buscaultra
```

## Estilo e fluxo de trabalho

- **Mensagens de commit** seguem [Conventional Commits](https://www.conventionalcommits.org/) e são escritas em inglês: `tipo: description`, com uma descrição curta. Tipos aceitos: `feat`, `fix`, `perf`, `refactor`, `docs`, `test`, `chore`, `ci`. Exemplo: `fix: open the context menu with the Menu key`.
- **Issues e PRs** são bem-vindos em inglês ou em português.
- **Pull requests** devem ser pequenos e focados em uma coisa. Um PR que mistura refatoração, correção e funcionalidade é difícil de revisar e demora mais para entrar.
- **Testes**: lógica nova precisa de testes. Correções de bug devem vir com um teste que falha antes da correção e passa depois.
- **Antes de abrir o PR**, rode `cargo test --workspace --locked` e `cargo clippy --workspace --all-targets -- -D warnings`.
- Use o [modelo de PR](../../.github/pull_request_template.md) e preencha o checklist.

## Licença das contribuições

O BuscaUltra é publicado sob a PolyForm Noncommercial 1.0.0. Para que esse modelo continue funcionando, as contribuições seguem duas regras.

**1. Certificado de Origem do Desenvolvedor (DCO).** Cada commit precisa de uma linha `Signed-off-by` com o seu nome e e-mail. Ela confirma que você tem direito de enviar aquele código. Para isso, use `git commit -s`. O texto completo do DCO 1.1 está em <https://developercertificate.org/>. Se você esquecer, adicione depois com `git commit --amend -s` (ou `git rebase --signoff` para vários commits).

**2. Concessão de direitos ao mantenedor.** Ao enviar uma contribuição, você concorda que o mantenedor do projeto, Alex Schmitt, pode relicenciar essa contribuição, inclusive sob termos comerciais. Na prática: o seu código pode passar a fazer parte de versões do BuscaUltra sob outra licença, incluindo uma licença que permita uso comercial. Você continua dono do que escreveu. Você só concede o direito de uso, modificação e redistribuição sob outras licenças, sem exclusividade e sem custo.

Se você não puder ou não quiser conceder esse direito, não envie a contribuição. Você pode sempre reportar problemas e sugerir ideias.

## Dúvidas

Se algo não estiver claro, abra uma issue com a pergunta. Prefira perguntar antes de gastar horas em uma mudança que talvez não entre.
