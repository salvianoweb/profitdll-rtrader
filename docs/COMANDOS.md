# Comandos

## Como mandar

O motor lê um arquivo na pasta de trabalho, `robo_multi_comando.json`, e responde em outro, `robo_multi_comando_resultado.json`. Não há porta de rede aberta: **quem escreve na pasta, opera a conta.** Proteja essa pasta.

O pedido tem um `id` seu e uma lista de comandos:

```json
{"id": "pedido-1", "comandos": [{"acao": "ordem_manual", "label": "WIN", "lado": 1, "qtd": 1, "stop_pts": 200, "gain_pts": 300}]}
```

A resposta traz o mesmo `id` e um resultado por comando, com `ok` verdadeiro ou falso e, se falso, o `erro`.

- O pedido é apagado **antes** de ser executado: se o motor cair no meio, a ordem não sai duas vezes.
- Pedido com 60 segundos ou mais não é executado: o motor só avisa.
- Escreva num arquivo provisório e renomeie, para o motor nunca ler pela metade. Espere a resposta antes do pedido seguinte.
- `ok` quer dizer que o motor **aceitou** o pedido. A execução aparece no registro e no retrato.

Um exemplo em Python:

```python
import json, os, time, uuid
from pathlib import Path

PASTA = Path(r"C:\minha\pasta")

def mandar(*comandos, espera=5):
    pedido = {"id": uuid.uuid4().hex, "comandos": list(comandos)}
    provisorio = PASTA / "pedido.tmp"
    provisorio.write_text(json.dumps(pedido), encoding="utf-8")
    os.replace(provisorio, PASTA / "robo_multi_comando.json")
    ate = time.time() + espera
    while time.time() < ate:
        try:
            r = json.loads((PASTA / "robo_multi_comando_resultado.json").read_text(encoding="utf-8"))
            if r["id"] == pedido["id"]:
                return r["resultados"]
        except (OSError, ValueError, KeyError):
            pass
        time.sleep(0.02)
    raise TimeoutError("o motor não respondeu: confira o registro antes de mandar de novo")

print(mandar({"acao": "checar_limites", "label": "WIN", "lado": 1, "qtd": 1}))
```

Os exemplos abaixo são os comandos, um por linha. `label` é `WIN`, `WDO` ou `BIT`; `lado` é `1` para compra e `-1` para venda.

## Ordens

```json
{"acao": "ordem_manual", "label": "WIN", "lado": 1, "qtd": 1}
{"acao": "ordem_manual", "label": "WDO", "lado": -1, "qtd": 2, "stop_pts": 5, "gain_pts": 10}
{"acao": "ordem_manual", "label": "WIN", "lado": 1, "qtd": 1, "preco_limite": 166000, "validade_min": 10}
{"acao": "ordem_manual", "label": "WIN", "lado": 1, "qtd": 1, "hora_entrada": "10:30", "hora_saida": "11:00"}
{"acao": "cancelar_ordem_manual", "label": "WIN"}
```

- Sem `preco_limite`, a ordem é a mercado.
- A ordem que não pode sair agora **espera** até 15 minutos (`validade_min`) e entra quando a trava deixar. Cada ativo guarda uma só: a nova substitui a que esperava.
- Uma ordem contrária à posição reduz ou fecha.

A rajada manda uma ordem a cada negócio do mercado. Na conta real, exige `confirmar`:

```json
{"acao": "rajada_manual", "label": "WIN", "lado": 1, "qtd": 1, "n": 5, "alternar": true, "confirmar": true}
```

Ela para com `parar_rajada_manual`.

## Fechar

```json
{"acao": "fechar", "label": "WIN"}
{"acao": "fechar", "label": "WIN", "preco_limite": 167000}
{"acao": "zerar_tudo"}
```

Com `preco_limite`, o preço vira o alvo, e o stop continua protegendo.

## Proteger a posição aberta

```json
{"acao": "set_stop", "label": "WIN", "valor": 150}
{"acao": "set_alvo", "label": "WIN", "valor": 400}
{"acao": "set_trailing", "label": "WIN", "valor": 100}
{"acao": "manual_operacao", "label": "WDO", "stop_pts": 5, "trail_gatilho_pts": 8, "trail_dist_pts": 3}
{"acao": "manual_operacao", "label": "WIN", "piso_gatilho_reais": 40, "piso_ganho_reais": 10}
{"acao": "listar_manual", "label": "WIN"}
{"acao": "limpar_manual", "label": "WIN"}
```

Só muda o campo que veio. Os campos: `stop_pts`, `gain_pts`, `stop_preco`, `gain_preco`, `trail_gatilho_pts`, `trail_dist_pts`, `piso_gatilho_pts`, `piso_gatilho_reais`, `piso_ganho_pts` e `piso_ganho_reais`.

Para as **próximas** ordens do operador já nascerem protegidas:

```json
{"acao": "manual_sinal", "sinal": "manual", "stop_pts": 200, "gain_pts": 300}
```

## Travar e destravar

```json
{"acao": "travar", "label": "WDO"}
{"acao": "destravar", "label": "WDO"}
{"acao": "travar_tudo", "valor": "fim por hoje"}
{"acao": "destravar_tudo"}
{"acao": "override_perda", "valor": 30}
{"acao": "checar_limites", "label": "WIN", "lado": 1, "qtd": 1}
```

`checar_limites` mostra cada trava e se ela deixaria a ordem passar, sem mandar nada. `override_perda` suspende a perda do dia por tantos minutos; a liquidação nunca é suspensa.

## Mudar um limite

```json
{"acao": "set_risco_ordens", "atributo": "max_ordens_minuto", "valor": 10}
{"acao": "set_risco_ordens", "atributo": "teto_contratos", "label": "WIN", "valor": 2}
{"acao": "set_risco_ordens", "atributo": "manual_ignora_risco", "valor": 0, "permanente": true}
{"acao": "set_risco_ordens", "atributo": "max_ordens_minuto", "valor": "padrao"}
```

Sem `permanente`, vale até o fim do pregão. Com ele, vale em toda subida, até ser mudado. A tabela dos ajustes está em [Proteções e limites](PROTECOES.md#os-ajustes-e-seus-padrões).

## Mudar a hora de zerar

```json
{"acao": "definir_parametro_agente", "nome": "zeragem_hora_win", "valor": "17:45", "permanente": false}
{"acao": "definir_parametro_agente", "nome": "zeragem_ligada_wdo", "valor": false, "permanente": false}
```

**Atenção:** este comando, sem `"permanente": false`, vale também nos outros dias. Algumas mensagens do motor citam `set_zeragem` e `set_sinal_win`: são os nomes que o servidor MCP, que não vem aqui, dá a este mesmo comando.

## Encerrar

```json
{"acao": "encerrar_motor", "motivo": "fim do dia", "confirmar": true}
```

Nas contas de day trade, fecha as posições antes de sair. Com `"zerar": false`, sai e deixa a posição com o stop e o alvo na corretora. **Fechar a janela do programa não zera nada.**

## Hora marcada

Um segundo arquivo, `agendamentos_mcp.json`, guarda comandos para uma hora:

```json
{"agendamentos": [{"id": "fecha-win", "ferramenta": "fechar", "hora": "16:30", "recorrencia": "uma_vez", "data": "2027-01-04", "ativo": true, "comandos": [{"acao": "fechar", "label": "WIN"}]}]}
```

Cada agendamento executa no máximo uma vez por dia. Se o motor estiver fora na hora, há 2 minutos de tolerância; depois disso ele é dado como perdido, e nunca executado atrasado.

## Todos os outros

[FUNCOES.md](../FUNCOES.md) lista os 67 comandos e os 43 ajustes, com os que não têm uso no RTrader marcados e o motivo.
