# RTrader

Motor de operação em Rust para o mini-índice (WIN), o mini-dólar (WDO) e o Bitcoin futuro (BIT) da B3, pela ProfitDLL da Nelogica. Recebe o mercado, executa as ordens do operador e protege a posição.

**Comece por aqui:** [Apresentação](docs/APRESENTACAO.md) · [A história](docs/HISTORIA.md) · [Arquitetura](docs/ARQUITETURA.md) · [Proteções e limites](docs/PROTECOES.md) · [Comandos](docs/COMANDOS.md) · [Instalar e rodar](docs/INSTALAR.md) · [Como é provado](docs/TESTES.md) · [Sinais](docs/SINAIS.md) · [Perguntas](docs/PERGUNTAS.md)

**Autoria e propriedade:** BYTETECH LTDA ([PROPRIEDADE.md](PROPRIEDADE.md)). **Licença:** [PolyForm Noncommercial 1.0.0](LICENSE.md).

**Projeto independente.** Não é da Nelogica, não é aprovado por ela e não fornece a ProfitDLL. ProfitDLL, Profit e Nelogica são nomes dos seus donos.

**[A história: o preço na tela tinha quinze minutos](docs/HISTORIA.md).** O atraso de 941 segundos, o código que deu errado, as rajadas, a latência medida e os nossos próprios erros.

> **Risco.** Este programa manda ordens de verdade. Um erro dele, da DLL, da rede ou de quem o opera pode causar perda financeira, inclusive maior que o capital depositado. Ele vem sem garantia nenhuma e não é recomendação de investimento. Comece sempre pelo simulador, com `--so-olhar`.

## O que você pode fazer

- **Pode:** ler, estudar, testar, mudar para uso não comercial e mandar sugestões.
- **Não pode:** vender, prestar serviço com ele ou usá-lo com fim comercial. Na dúvida, vale o texto da [licença](LICENSE.md), em inglês.
- Para outro uso, peça uma licença à BYTETECH LTDA.

## Como sugerir uma melhoria

Qualquer pessoa pode sugerir; **nada entra sem a aprovação do dono**. O caminho está em [CONTRIBUTING.md](CONTRIBUTING.md). Falha de segurança tem caminho próprio: [SECURITY.md](SECURITY.md).

## O que ele faz

- Só muda a posição **com execução confirmada** pela corretora.
- Põe o **stop e o alvo na corretora**: se o programa cair, eles continuam lá.
- **Trava a conta** na perda do dia, na meta e em outros limites, e zera no horário.
- Ao subir no meio do pregão, **reconhece a posição e as ordens** que deixou.
- Vigia a DLL e a conexão, e **sobe de novo** quando elas travam.
- Grava o livro de ofertas, por preço e ordem a ordem.
- Tem um encaixe para um sinal automático. **Nenhum sinal vem incluído.**

O que ele não faz, e o que não está protegido, está na [Apresentação](docs/APRESENTACAO.md#o-que-ele-não-faz) e em [Proteções](docs/PROTECOES.md#o-que-não-está-protegido).

## Compilar e testar

Windows de 64 bits e Rust 1.99 (`x86_64-pc-windows-gnu`). Nenhuma biblioteca de terceiros. **Os testes não usam a DLL, conta nem internet:**

```
cargo test --release --features ensaio
cargo test --release
python ferramentas/mutar.py --conferir
cargo build --release
```

## Rodar

A ProfitDLL não vem aqui: ela é da Nelogica, com licença e contrato próprios. O RTrader só chama funções descritas no manual dela, e não houve engenharia reversa. O passo a passo, do simulador à conta real, está em [Instalar e rodar](docs/INSTALAR.md).

O servidor MCP, o painel e a rotina que baixa a história do mercado não fazem parte deste repositório.
