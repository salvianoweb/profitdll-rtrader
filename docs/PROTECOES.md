# Proteções e limites

## As três regras da posição

1. **A posição só muda com execução confirmada pela corretora.** Nunca porque a ordem foi mandada.
2. **A saída a mercado espera o fim das ordens vivas**, para não vender duas vezes. Há uma exceção de prazo (`oco_cancel_espera_s`, 3 s): se só faltam o stop e o alvo e a corretora não responde, ele sai mesmo assim, e depois confere se sobrou algo.
3. **Ao zerar, o motor cancela o que sobrou** e acompanha até a corretora confirmar.

## As 15 travas de uma ordem nova

Toda ordem que abre ou aumenta uma posição passa por elas. **Fechar e reduzir nunca são barrados.**

| trava | barra quando |
|---|---|
| conta | a conta está travada, ou o motor vai encerrar ou trocar de conta |
| ativo | o operador travou o ativo |
| leilão | há leilão, ou ele acabou e ainda não veio negócio nem livro fresco |
| posição | a corretora mostra uma posição diferente da do motor |
| janela do ativo | está fora do horário de entrada |
| zeragem | já passou a hora de zerar o ativo |
| contratos | passa do teto do ativo |
| contratos da conta | passa do limite por ativo ou somado |
| margem | o capital não cobre a margem |
| dia do ativo | o ativo bateu no limite de perda ou de ganho dele |
| ordens por minuto | o ritmo passou do teto |
| sinal, janela do sinal, dia do sinal, notícia | só para ordens de um sinal automático |

> **Atenção:** por padrão, `manual_ignora_risco` está **ligado**: as ordens do operador não passam por "dia do ativo" nem por "contratos da conta". As outras valem para ele também. Para valerem todas, ponha 0.

## Os limites que fecham tudo

O resultado do dia que o motor usa é o realizado, mais a posição aberta, menos as taxas. Quando ele chega a um destes limites, a conta **trava**: nada novo abre, nem ordem do operador, até alguém mandar `destravar_tudo` ou virar o dia.

| limite | padrão | o que fecha |
|---|---|---|
| perda do dia | 2% do capital | tudo |
| meta do dia | o resultado que deixa 2% do capital depois de 20% de imposto | tudo |
| liquidação | 50% do capital | tudo; vale mesmo com a perda do dia suspensa |
| perda da semana e do mês | desligadas | tudo |
| perda do dia em reais | R$ 1.000 | as posições de sinal |
| queda desde o pico do dia | R$ 1.500 | as posições de sinal |
| perdas seguidas | 8, contando também as do operador | as posições de sinal |

Nas três últimas, com `manual_ignora_risco` em 0, fecha também a posição do operador.

Com os valores padrão (capital de R$ 10.000), a conta para em **R$ 200 de perda** ou em **R$ 250 de ganho**.

**A zeragem do dia** fecha o que estiver aberto às 18:10 (WIN e WDO) e às 19:50 (BIT).

## A proteção de cada posição

O operador ou o sinal escolhe. **Não há stop automático:** ordem sem stop fica sem stop.

- **Stop e alvo** ficam na corretora. Quando um executa, o motor cancela o outro.
- **Trailing** segue o preço a uma distância, depois de um gatilho, movendo o stop.
- **Piso** garante um ganho mínimo depois que a posição passou de um valor.
- **Perna recusada** pela corretora: só ela para, com nova tentativa a cada minuto. A outra continua.

## Quando as coisas dão errado

| o que acontece | o que o motor faz |
|---|---|
| a ordem executa em partes | conta só o que executou; a proteção acompanha a quantidade |
| a ordem fica sem resposta | consulta a corretora a cada 2 s; se seguir calada, vale a posição que ela informa |
| a conexão com as ordens cai | deixa o stop e o alvo na corretora; na volta, espera saber o que executou antes de agir |
| a posição muda por fora (celular, outra tela) | adota ou larga a posição, e avisa |
| há uma ordem esquecida em outra tela | avisa |
| os negócios chegam atrasados | os sinais não entram; sair, sai sempre |
| a DLL congela | sobe de novo, no máximo 2 vezes por hora |
| o programa cai com posição aberta | na volta, reconhece a posição e as ordens que deixou |
| o disco enche ou o registro trava | a decisão continua; o registro espera |

## O que não está protegido

- **Falta de internet ou de luz.** O stop e o alvo na corretora continuam, mas trailing, piso, zeragem e limites do dia dependem do programa no ar.
- **Preço que pula.** O stop na corretora só aceita executar até R$ 20 por contrato além do preço (`oco_folga_stop_reais`). Se o mercado saltar mais que isso, ele pode não executar, e a perda é maior que a prevista.
- **Fechar a janela** do programa não zera a posição.
- **Os limites do código são um ponto de partida**, não uma recomendação. Ajuste aos seus.

## Os ajustes e seus padrões

Mudam com `set_risco_ordens` ([Comandos](COMANDOS.md)). Os que têm três valores são WIN / WDO / BIT. Ligado = 1, desligado = 0.

| ajuste | padrão | o que é |
|---|---|---|
| `capital_alocado` | 10000 | a base das porcentagens (R$); a conta do simulador usa 100000 e a swing, 20000 |
| `pct_liquidacao` | 0.02 | a perda do dia que fecha tudo |
| `pct_liquidacao_total` | 0.5 | a liquidação |
| `meta_liquida_pct` | 0.02 | a meta do dia, depois do imposto |
| `ir_pct` | 0.2 | o imposto usado na conta da meta |
| `margem_contrato` | 155 / 150 / 100 | a margem por contrato (R$) |
| `entrada_ini_hhmm` | 900 / 900 / 900 | o começo da janela de entrada |
| `entrada_fim_hhmm` | 1830 / 1830 / 2000 | o fim da janela de entrada |
| `teto_contratos` | 1000 / 800 / 20 | o máximo por ativo |
| `limite_contratos_individual` | 10 | o máximo por ativo, na conta |
| `limite_contratos_total` | 10 | o máximo somado, na conta |
| `max_ordens_minuto` | 30 | o ritmo das ordens |
| `manual_ignora_risco` | 1 | o operador não passa pelos limites do dia do ativo e de contratos da conta |
| `oco_ligado` | 1 | o stop e o alvo ficam na corretora |
| `oco_cancel_espera_s` | 3 | quanto a saída espera o cancelamento |
| `oco_folga_stop_reais` | 20 | até onde o stop aceita executar além do preço (R$ por contrato) |
| `perda_maxima_dia_global` | 1000 | a perda do dia em reais |
| `drawdown_maximo` | 1500 | a queda desde o pico do dia (R$) |
| `perdas_consecutivas_max` | 8 | as perdas seguidas |
| `perda_max_semana` | 0 | a perda da semana (R$; 0 = desligado) |
| `perda_max_mes` | 0 | a perda do mês (R$; 0 = desligado) |
| `perda_dia_inclui_flutuante` | 0 | a posição aberta conta no limite do dia de cada sinal |
| `vigia_dll_limite_s` | 30 | o silêncio que faz a DLL ser dada como congelada |
| `livro_de_ofertas` | 0 | gravar o livro ordem a ordem: 0 não, 1 WIN, 2 WIN e WDO |
