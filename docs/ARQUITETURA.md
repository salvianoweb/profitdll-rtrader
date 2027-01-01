# Arquitetura

## A ideia

Uma única thread é dona de todo o estado: a posição, as ordens, os limites. Ela nunca espera por nada: nem pela corretora, nem pelo disco, nem pela tela. O que ela decide vira um recado para outra thread executar.

```mermaid
flowchart LR
    DLL[ProfitDLL] -->|aviso| R[recepção<br/>só empacota]
    R --> N[NÚCLEO<br/>decide]
    N --> E[envio]
    E -->|ordem| DLL
    O[operador<br/>comandos] --> N
    N -.-> G[registro]
    N -.-> F[retrato]
    DLL -.-> L[livros]
    V[ronda] -.->|vigia| DLL
```

- **Recepção.** A DLL chama uma função do motor a cada aviso. Ela só copia os dados para uma fila e devolve: a DLL nunca espera por nós.
- **Núcleo.** Recebe um evento de cada vez (um negócio, uma mudança no livro, a resposta de uma ordem, um comando) e decide. Não lê nem escreve arquivo, e não conhece a DLL.
- **Envio.** A única thread que manda ordem para a corretora.
- **Ao lado, sem segurar ninguém:** o registro, o retrato do estado, a gravação dos livros e a ronda, que vigia a conexão e a DLL.

As threads do núcleo e do envio ficam acordadas por um instante depois de cada evento, porque acordar custa dezenas de microssegundos. Sem evento, dormem.

## Por que assim

**O mesmo núcleo roda em três lugares:** no pregão, com a DLL; num pregão gravado, com `rtrader fita`; e nos testes, com uma corretora de mentira que atrasa, recusa e perde avisos. Não há uma versão de teste das regras: é o mesmo código.

**Um dono só** evita uma classe inteira de defeitos: duas partes do programa mexendo na mesma posição ao mesmo tempo.

## A vida de uma ordem

```mermaid
stateDiagram-v2
    [*] --> Pedida: operador ou sinal
    Pedida --> Barrada: uma das 15 travas
    Pedida --> ACaminho: enviada
    ACaminho --> Viva: a corretora aceitou
    ACaminho --> Recusada
    Viva --> Parcial: executou uma parte
    Viva --> Executada
    Parcial --> Executada
    Viva --> Cancelada
    Parcial --> Cancelada
    Executada --> [*]
    Cancelada --> [*]
    Recusada --> [*]
    Barrada --> [*]
```

A posição só muda em **Parcial** e **Executada**. Uma ordem que fica calada é consultada; se a resposta não vem, quem decide é a posição que a corretora informa.

## Os arquivos do código

| arquivo | o que faz |
|---|---|
| `nucleo.rs` | a decisão: as travas, os limites, a vez de cada pedido |
| `mesa.rs` | a posição e as ordens de um ativo: executar, reduzir, proteger, sair |
| `gestao.rs` | stop, alvo, trailing e piso |
| `comandos.rs`, `pasta.rs` | os comandos do operador e o arquivo por onde chegam |
| `agenda.rs` | comandos e ordens com hora marcada |
| `dll.rs` | a conversa com a ProfitDLL |
| `ponte.rs`, `mapa.rs` | o envio, a leitura da conta, o número de cada ordem |
| `motor.rs` | as threads e as filas |
| `vivo.rs` | a subida, a sessão e a troca de conta |
| `vigia.rs` | a DLL congelada, a conexão, a cotação calada ou atrasada |
| `estado.rs`, `retrato.rs` | o que se guarda para subir de novo, e a foto para um painel |
| `registro.rs`, `rajada.rs`, `entrega.rs`, `atraso.rs` | o registro do dia e as medidas de atraso |
| `livros.rs`, `ofertas.rs` | a gravação dos dois livros |
| `slots.rs`, `sinais.rs`, `historia.rs` | o encaixe de um sinal e o preparo do dia |
| `corretora.rs`, `fita.rs` | a corretora de mentira e o pregão gravado |
| `conta.rs`, `estacoes.rs`, `ajustes.rs` | a conta desta máquina e os limites |

## Os arquivos que o motor usa

Na **pasta de trabalho** (`--pasta`):

| arquivo | o que é |
|---|---|
| `estacoes.json` | qual máquina é esta e quais contas ela tem |
| `robo_multi_comando.json` | o pedido do operador; o motor responde em `robo_multi_comando_resultado.json` |
| `robo_multi_live_AAAAMMDD.json` | o retrato do estado, para um painel |
| `robo_multi_log.csv` | o registro |
| `payroll_calendario.json` | opcional: nos dias de payroll dos EUA, a conta real sobe no simulador |
| `so_gravar.txt` | opcional: outros contratos de que só se grava o livro |

Na **pasta de dados** (`--dados`): os livros gravados, os ajustes permanentes (`permanentes.txt`), a história para os sinais e a trava que impede dois motores ao mesmo tempo.

## Os códigos de saída

| código | quer dizer | o `subir.bat` |
|---|---|---|
| 0 | fim normal | encerra |
| 1 | não pode subir | encerra |
| 2 | chamado errado | encerra |
| 75 | precisa subir de novo | sobe, e conta como queda |
| 76 | trocar de conta | sobe na outra |
| 77 | tentar de novo, sem que nada tenha caído | sobe |
| outro | o programa caiu | sobe, até 20 vezes |
