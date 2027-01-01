# Como é provado

Nada aqui pede confiança. Os testes não usam a DLL, conta nem internet: qualquer pessoa os roda.

```
cargo test --release --features ensaio
cargo test --release
python ferramentas/mutar.py
```

A primeira linha testa com dois sinais de prova; a segunda, o motor que opera, sem sinal. As duas precisam passar.

## A corretora de mentira

`src/corretora.rs` guarda as ordens como a bolsa guardaria. Ela atrasa a ida e a volta, executa em partes, recusa, deixa o cancelamento perder a corrida para a execução e **some com avisos**. O motor testado é o mesmo que opera.

## O caos

`tests/caos.rs` sorteia dias ruins: atrasos, recusas, avisos perdidos, a conexão caindo e o operador fechando pelo celular. No fim de cada dia, três coisas têm de valer:

1. nada aberto e nenhuma ordem viva;
2. a conta do motor igual à da corretora;
3. a posição nunca maior do que se pediu.

São 300 dias por padrão. Para mais: `set CAOS=5000` antes do `cargo test`. O sorteio é repetível: a mesma semente dá o mesmo dia.

## As quebras de propósito

Um teste que nunca falha não prova nada. `ferramentas/mutar.py` estraga o código em 195 lugares, um de cada vez, numa cópia, e confere que algum teste percebe. A quebra que passa despercebida aparece como `SOBREVIVEU`: falta um teste ali. Demora: com `--conferir` ele só confere a lista, e com um trecho de nome roda só aquelas.

## Os pregões gravados

`rtrader fita` toca um pregão gravado no mesmo núcleo que opera e mostra cada operação. Antes de cada versão, 113 pregões são tocados, e o resultado precisa ser igual ao da versão anterior, a não ser onde a mudança foi pedida. As gravações não estão neste repositório. O formato do arquivo está em `src/fita.rs`.

## A documentação

`tests/documentos.rs` executa os comandos de [Comandos](COMANDOS.md), carrega o `estacoes.json` de [Instalar](INSTALAR.md) e compara a tabela de [Proteções](PROTECOES.md) com os padrões do código. Se um deles mudar sem o outro, o teste falha.

## O que os testes não provam

- **A DLL e a corretora de verdade.** Elas podem se comportar de um jeito que ninguém previu.
- **A velocidade na sua máquina.** Meça com `rtrader velocidade`.
- **Que um sinal ganha dinheiro.**
