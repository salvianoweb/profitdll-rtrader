# RTrader 1.3.3 — a lista de conferência das funções

Os comandos e os ajustes que o motor atende. `[ ]` falta, `[n]` pronta e com teste, `[–]` sem objeto nesta versão (o comando responde por quê).

## Contrato dos comandos na versão 1.3.3

- O teste `nenhum_nome_do_motor_atual_ficou_desconhecido` verifica reconhecimento de 67 comandos e 43 ajustes, inclusive recusas documentadas. Os testes específicos cobrem o comportamento. A lista não comprova utilização com a DLL.
- `ordem_manual`, `enviar_ordem`, `fechar` — omitir `preco_limite` ou usar `null` solicita mercado. Zero, negativo, booleano, texto inválido e valor inferior a um tick geram erro sem enviar ou substituir a ordem. A exceção é `fechar`: zero ou texto vazio fecham a mercado, porque recusar deixaria a posição aberta. Textos numéricos com vírgula são aceitos. O limite de compra arredonda para baixo e o de venda para cima. Ticks no código: WIN 5, WDO 0,5 e BIT 20. No fechamento, o limite define o alvo e preserva as demais proteções.
- `alterar_horario_ordem` — se a saída não for posterior à entrada, o comando falha e mantém os prazos originais, inclusive com `limpar`.
- `rajada_manual` — a confirmação em conta real continua obrigatória. As travas são conferidas antes de aumentar a posição no mesmo negócio. Com o negócio atrasado mais de 500 ms, ou fora de ordem, nada abre: ela espera o preço atual. A que fecha não espera.
- `alterar_ordem` — aumentar a quantidade passa pelos limites de uma ordem nova, só na parte que abre; diminuir e mudar o preço, não. Quantidade zero, negativa ou que não passa do já executado é recusada. O comando responde que o pedido saiu; se foi recusado, e por quê, sai no registro (`ALTERAR_ORDEM`).
- `--so-olhar` — sem consumo de comandos MCP e agendas. Sem envio, alteração ou cancelamento. O ensaio ainda grava arquivos e requer isolamento.
- O arquivo `permanentes.txt` ausente equivale a usar os padrões. Arquivo inacessível após as tentativas ou com bytes nulos desliga os sinais. Uma linha recusada gera `PERMANENTE_RECUSADO`. A configuração da estação deve ser conferida na linha `SINAIS`.
- Os comandos de sinal (`set_qtd_sinal`, `manual_sinal`, `set_risco_sinal`, `sinal_ligado_<nome>`, `set_lote` do WIN) continuam reconhecidos. Desde a 1.2.0 não há sinal no motor: pedir um dá erro sem mudar nada. Com o nome `manual`, os que valem para o operador seguem valendo.

## Os 67 comandos ao vivo

### Ordens do operador
- [n] `ordem_manual`
- [n] `rajada_manual`
- [n] `parar_rajada_manual`
- [n] `cancelar_ordem_manual`
- [n] `enviar_ordem`
- [n] `alterar_ordem`
- [n] `cancelar_ordem`
- [n] `cancelar_ordens_ativo`
- [n] `alterar_horario_ordem`
- [n] `fechar`
- [n] `zerar_tudo`

### Posição e proteção
- [n] `manual_operacao`
- [n] `manual_sinal`
- [n] `limpar_manual`
- [n] `listar_manual`
- [n] `passar_ao_manual`
- [n] `adotar_posicao_manual`
- [n] `ajustar_posicao`
- [n] `set_stop`
- [n] `set_alvo`
- [n] `set_trailing`
- [n] `set_gestao`

### Travas e limites
- [n] `travar`
- [n] `destravar`
- [n] `travar_tudo`
- [n] `destravar_tudo`
- [n] `destravar_meta`
- [n] `destravar_meta_tudo`
- [n] `destravar_perda`
- [n] `destravar_perda_tudo`
- [n] `override_perda`
- [n] `liberar_disjuntores`
- [n] `checar_limites`
- [n] `set_risco_ordens`
- [n] `set_risco_sinal`
- [n] `remover_risco_sinal_sessao`
- [n] `set_meta`
- [n] `set_global`

### Quantidade e parâmetros
- [n] `set_qtd_sinal`
- [n] `remover_qtd_sinal_sessao`
- [n] `set_lote`
- [n] `set_param`
- [n] `definir_parametro_agente`
- [n] `listar_parametros_sessao`
- [n] `remover_parametro_sessao`
- [n] `listar_overrides_permanentes`
- [n] `remover_override_permanente`
- [n] `listar_regras_alteradas`
- [n] `restaurar_regras_dia`

### Ativos, conta e motor
- [–] `ativo_operacao` — sem objeto nesta versão: o RTrader opera so' WIN, WDO e BIT
- [–] `assinar_ticker` — sem objeto nesta versão: o RTrader opera so' WIN, WDO e BIT
- [–] `operar_ticker_swing` — sem objeto nesta versão: o RTrader opera so' WIN, WDO e BIT
- [n] `trocar_conta`
- [n] `encerrar_motor`
- [–] `receptor` — sem objeto nesta versão: o motor inteiro ja' e' em Rust, nao ha' o que ligar
- [n] `diagnostico_memoria`
- [–] `fonte_opcional` — sem objeto nesta versão: o RTrader so' usa a corretora

### Ligados a peças que saem (IA do agente, estudos de opções)
- [–] `ensinar_agente` — sem objeto nesta versão: o RTrader nao tem a IA do agente
- [–] `ensinar_agente_com_evidencia` — sem objeto nesta versão: o RTrader nao tem a IA do agente
- [–] `perguntar_agente` — sem objeto nesta versão: o RTrader nao tem a IA do agente
- [–] `aprovar_proposta_agente` — sem objeto nesta versão: o RTrader nao tem a IA do agente
- [–] `rejeitar_proposta_agente` — sem objeto nesta versão: o RTrader nao tem a IA do agente
- [–] `revogar_decisao_ia_agente` — sem objeto nesta versão: o RTrader nao tem a IA do agente
- [–] `marcar_diretiva_implementada_agente` — sem objeto nesta versão: o RTrader nao tem a IA do agente
- [–] `promover_pleno_orcamento_agente` — sem objeto nesta versão: o RTrader nao tem a IA do agente
- [–] `estudar_opcoes` — sem objeto nesta versão: o estudo de opcoes nao faz parte do motor
- [–] `estudar_whale_opcoes` — sem objeto nesta versão: o estudo de opcoes nao faz parte do motor

## Os 43 ajustes ao vivo (`set_risco_ordens`)

- [n] `capital_alocado`
- [n] `pct_liquidacao`
- [n] `meta_liquida_pct`
- [n] `ir_pct`
- [n] `pct_alerta`
- [–] `alavancagem_acoes` — sem objeto nesta versão: o RTrader opera so' WIN, WDO e BIT
- [n] `margem_contrato`
- [n] `entrada_ini_hhmm`
- [n] `entrada_fim_hhmm`
- [n] `max_ordens_minuto`
- [n] `estagionamento_min_s`
- [n] `teto_contratos`
- [–] `colar_fechamento_reais` — sem objeto nesta versão: a saida cancela as pernas e sai a mercado, nao ha' ordem de fechamento parada para colar
- [–] `envio_incerto_max_s` — sem objeto nesta versão: a ordem calada e' consultada a cada 2 s e resolvida pela posicao em 10 s; a que a corretora diz viva e' cancelada, e a outra espera o fim dela (ate' 1 min)
- [n] `oco_ligado`
- [n] `oco_folga_stop_reais`
- [n] `oco_alterar_min_s`
- [n] `oco_cancel_espera_s`
- [n] `oco_max_falhas`
- [n] `perda_max_semana`
- [n] `perda_max_mes`
- [–] `swing_teto_descoberto_opcao` — sem objeto nesta versão: o RTrader opera so' WIN, WDO e BIT
- [–] `swing_pct_posicao_max` — sem objeto nesta versão: o RTrader opera so' WIN, WDO e BIT
- [–] `swing_stop_corretora` — sem objeto nesta versão: o RTrader opera so' WIN, WDO e BIT
- [n] `colar_entrada_reais`
- [–] `alerta_externo_ligado` — sem objeto nesta versão: o RTrader nao manda nada para fora desta maquina: os alertas estao no registro
- [n] `manual_ignora_risco`
- [n] `adocao_desktop_manual`
- [n] `limite_ativo_inclui_flutuante`
- [n] `perda_dia_inclui_flutuante`
- [n] `noticia_bloqueio_ligado`
- [n] `noticia_bloqueio_antes_min`
- [n] `noticia_bloqueio_depois_min`
- [n] `noticia_bloqueio_estrelas`
- [n] `vigia_dll_ligado`
- [n] `vigia_dll_relancar`
- [n] `vigia_dll_limite_s`
- [–] `adocao_pelo_aviso` — sem objeto nesta versão: a execucao de fora entra na conta na hora, sempre
- [n] `ordem_de_fora_aviso`
- [–] `r2_dobra_no_dreno` — sem objeto nesta versão: o motor inteiro ja' e' em Rust, nao ha' o que ligar
- [–] `r3_pernas_nativas` — sem objeto nesta versão: o motor inteiro ja' e' em Rust, nao ha' o que ligar
- [–] `r4_saida_nativa` — sem objeto nesta versão: o motor inteiro ja' e' em Rust, nao ha' o que ligar
- [–] `r2_entrada_no_dreno` — sem objeto nesta versão: o motor inteiro ja' e' em Rust, nao ha' o que ligar

Só do RTrader, com teste: `livro_de_ofertas`, de quantos se grava o livro ordem a ordem (0 nenhum, 1 o WIN, 2 o WIN e o WDO).

## O que o motor faz sozinho
- [n] a ordem cedo que a corretora recusa, para abrir o caminho (WIN, WDO, BIT)
- [n] meta do dia de 2% líquida e perda do dia de 2%: fecha tudo e trava
- [n] margem conferida antes de toda ordem que aumenta a posição
- [n] teto de ordens por minuto e teto de contratos
- [n] volta do leilão: a entrada espera negócio fresco ou livro fresco; a saída nunca espera
- [n] stop e alvo como ordens na corretora, com o trailing movendo o stop
- [n] uma perna executa, a outra é cancelada
- [n] saída: solicita cancelamento das pernas, aguarda confirmação ou a exceção de prazo em `Mesa::levar_a_saida`, sai a mercado
- [n] posição aberta ou fechada por fora (Desktop, celular): adota ou larga
- [n] perna editada por fora: aceita a quantidade do operador
- [n] o ganho do operador sai pela ordem limite que já está na bolsa; dois passos além dela, a mercado
- [n] a ordem contrária com `preco_limite` fecha por aquele preço; reduzir ou virar a limite, ou com `hora_saida`, é recusado
- [n] ordem de fora viva sem posição: avisa, nunca cancela
- [n] zeragem no horário
- [n] reinício no meio do pregão pela posição da corretora
- [n] vigia da DLL congelada e relançamento
- [n] contrato vigente pela DLL; dia de payroll no simulador
- [n] atraso de cada sinal pela hora da bolsa
- [n] comandos e ordens com hora marcada (`agendar_comando`, `agendar_ordem_abertura`): `src/agenda.rs`
- [n] queda e volta da conexão no registro (`CONEXAO_CAIU`, `RECONEXAO`)
- [n] a liquidação em 50% do capital, à parte da perda do dia
