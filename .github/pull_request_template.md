## O que muda

<!-- Descreva a mudança em poucas frases. -->

## Por que

<!-- Qual problema ou necessidade motiva a mudança. Link para a issue, se houver: Closes # -->

## Como testei

<!-- Passos manuais e testes automatizados. Para mudança na interface ou no serviço, diga em qual Windows testou. -->

## Checklist

- [ ] Testes adicionados ou atualizados para a lógica nova (correções de bug incluem teste que falha antes da correção)
- [ ] `cargo test --workspace --locked` passa
- [ ] `cargo clippy --workspace --all-targets -- -D warnings` passa sem avisos
- [ ] Commits seguem `tipo: descrição` em português do Brasil
- [ ] Commits assinados com `git commit -s` (DCO, veja CONTRIBUTING.md)
- [ ] PR pequeno e focado em uma coisa
