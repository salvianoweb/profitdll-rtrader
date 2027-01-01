# Como contribuir

Obrigado pelo interesse. Três regras valem para tudo:

1. **Nada entra sem a aprovação do dono do projeto.** Uma sugestão pode ser recusada, adiada ou aceita em parte, sem prazo de resposta.
2. **Aprovar aqui não põe nada em operação.** O que é aceito ainda passa pela bateria completa e por uma versão nova, decidida à parte.
3. **Só entra o que vier com o [termo de contribuição](TERMO_DE_CONTRIBUICAO.md) aceito.**

## Antes de escrever código

Abra uma *issue* contando o problema ou a ideia. Para mudança pequena e óbvia, pode mandar direto.

## O pedido (*pull request*)

- **Um assunto por pedido**, o menor possível.
- **Conte** o que acontece hoje, quando, e o que passa a acontecer.
- **Traga um teste** que falha sem a mudança e passa com ela.
- **Rode** antes: `cargo test --release --features ensaio`, `cargo test --release` e `python ferramentas/mutar.py --conferir`.
- **Siga o estilo** do arquivo. O código é em português, sem acento nos `.rs`.

## O que não é aceito

- Biblioteca nova, `build.rs`, macro procedural, binário ou arquivo que não dê para ler. O projeto não tem dependências, de propósito.
- Código que acesse a internet, leia credenciais ou escreva fora das pastas do motor.
- Mudança em `.github/`, na licença ou nos limites de risco, sem combinar antes.
- Sinal ou estratégia de operação.
- Conta, senha, chave, registro de operação real, ou material da Nelogica ou de outra empresa.

## Como é a revisão

O código é lido inteiro antes de rodar. Os testes rodam nas máquinas do GitHub, sem nenhuma credencial, e só depois de alguém do projeto liberar. Código de fora nunca roda numa máquina que opera.
