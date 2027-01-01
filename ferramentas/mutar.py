"""Quebra o codigo de proposito, uma quebra por vez, e confere que algum teste percebe. A que ninguem percebe aparece como
SOBREVIVEU: falta teste (ou a linha nao faz falta). Trabalha em copias; o codigo de verdade nao e' tocado.

    python ferramentas/mutar.py --conferir  # so valida a lista de alvos
    python ferramentas/mutar.py [trecho do nome ...]

Cada copia compila na pasta dela, mesmo com CARGO_TARGET_DIR ligado: numa pasta so', uma testa o programa da outra e o
resultado nao vale.

Os testes rodam com os sinais de prova (`--features ensaio`). A quebra com LIMPO no fim e' do motor sem sinal: roda na compilacao de producao.
"""
import os
import shutil
import subprocess
import sys
import time
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path

RAIZ = Path(__file__).resolve().parent.parent
TRABALHO = RAIZ / 'target' / 'mutar'
LIMPO = 'limpo'
M = [  # (nome, arquivo, o que estava, o que fica[, LIMPO])
 ('a caminho nao conta na exposicao', 'mesa.rs', "let abre: i64 = self.vivas().filter(|o| matches!(o.papel, Papel::Entrada | Papel::Dobra)).map(Ordem::resta).sum();", "let abre: i64 = 0;"),
 ('aviso repetido conta duas vezes', 'mesa.rs', 'let dq = s.executada - o.executada;', 'let dq = s.executada;'),
 ('sai sem esperar a perna cair', 'mesa.rs', 'if !(passou && so_pernas && !ja_saiu) {', 'if false {'),
 ('perna fica sem posicao', 'mesa.rs', '.filter(|o| o.viva() && (o.papel.perna() || saindo && o.preco > 0.0))', '.filter(|o| o.viva() && saindo && o.preco > 0.0)'),
 ('cancelamento sem resposta nao se repete', 'mesa.rs', 'o.perguntou = agora;', 'o.perguntou = i64::MAX / 2;'),
 ('sobra vira posicao', 'mesa.rs', "self.dono = None;\n            self.op = None;\n            self.manual = GestaoManual::default();\n            return;", 'return;'),
 ('posicao em duvida nao barra', 'nucleo.rs', '("posicao", !m.em_duvida(),', '("posicao", true,'),
 ('leilao nao barra', 'nucleo.rs', '!self.leilao[i] && !self.espera_fresco[i]', '!self.leilao[i]'),
 ('leilao em curso nao barra', 'nucleo.rs', '!self.leilao[i] && !self.espera_fresco[i]', '!self.espera_fresco[i]'),
 ('conta travada nao barra', 'nucleo.rs', '("conta", self.trava.is_none() && self.depois.is_none(),', '("conta", self.depois.is_none(),'),
 ('ativo travado nao barra', 'nucleo.rs', '("ativo", !self.ativo_travado[i],', '("ativo", true,'),
 ('sem margem passa', 'nucleo.rs', 'aj.capital_alocado <= 0.0 || cabe,', 'true || cabe,'),
 ('teto de contratos passa', 'nucleo.rs', '("contratos", ate(teto, m.exposicao()),', '("contratos", true,'),
 ('zeragem nao barra', 'nucleo.rs', 'self.zeragem[i].map_or(true, |z| s < z)', 'true'),
 ('zeragem nao fecha', 'nucleo.rs', 'if m.livre() || m.saindo() || !self.zeragem', 'if true || !self.zeragem'),
 ('meta nao trava', 'nucleo.rs', 'self.trava = Some(motivo);', ''),
 ('meta nao fecha', 'nucleo.rs', 'self.fechar_tudo(agora, motivo, out, fatos);\n            }', '}'),
 ('meta trava em laco', 'nucleo.rs', 'if self.nivel_disparado != Some(nivel) {', 'if true {'),
 ('override nao suspende', 'nucleo.rs', 'self.nivel_perda().filter(|_| agora >= self.sem_perda)', 'self.nivel_perda()'),
 ('semana errada', 'nucleo.rs', '|d| (d + 3).div_euclid(7)', '|d| d.div_euclid(7)'),
 ('sinal nao vence', 'nucleo.rs', 'relogio - s.ms > SINAL_VALE_MS || agora / MS - s.ms > SINAL_VALE_MS', 'false'),
 ('sinal velho reentra', 'nucleo.rs', 's.ms <= self.ultima_entrada[i]', 'false'),
 ('quatro operacoes', 'nucleo.rs', 'self.ops[i] >= OPS_DIA', 'self.ops[i] > OPS_DIA'),
 ('nao para no dia positivo', 'nucleo.rs', 'self.ops[i] != 0 && self.ganho[i] > 0.0', 'false'),
 ('dobra sem conferir o risco', 'nucleo.rs', ' || self.pode_abrir(agora, dono, Ativo::Win, op.lote).is_err()', ''),
 ('dia meio visto vale', 'nucleo.rs', 'self.dia_vale = n.tipo == TT_LEILAO || segundo_do_dia(n.ms) < DIA_VALIDO_ATE_S;', 'self.dia_vale = true;'),
 ('operador sobre o sinal', 'nucleo.rs', 'if !m.livre() && m.dono != Some(Dono::Manual) {', 'if false {'),
 ('virar perde o resto', 'nucleo.rs', 'o.qtd -= tem;', 'o.qtd = 0;'),
 ('ordem vencida sai', 'nucleo.rs', 'if agora > o.ate {', 'if false {'),
 ('limite nao expira', 'mesa.rs', 'if o.viva() && agora >= o.expira {', 'if false {'),
 ('caminho nao cancela', 'nucleo.rs', 'filter(|c| agora >= c.cancela)', 'filter(|_| false)'),
 ('caminho no pregao', 'nucleo.rs', 'if (8 * 3600 + 54 * 60 + 30..20 * 3600 + 5 * 60).contains(&s) {', 'if false {'),
 ('rajada sem teto', 'nucleo.rs', 'if j.feitas >= j.n ||', 'if j.feitas > j.n ||'),
 ('stop some no reinicio', 'mesa.rs', 'papel == Papel::Stop && decide > 0.0 &&', 'papel == Papel::Stop &&'),
 ('livro cruzado decide', 'mesa.rs', 'self.bid > 0.0 && self.bid < self.ask &&', 'self.bid > 0.0 &&'),
 ('negocio velho decide', 'mesa.rs', '&& velho && self.livro_bom(cx.agora)', '&& false'),
 ('perna nao acompanha a quantidade', 'mesa.rs', 'if qtd != o.resta() && !segura ||', 'if'),
 ('falha de perna sem fim', 'mesa.rs', 'n < cx.aj.oco_max_falhas || agora - em >= 60 * S', 'true'),
 ('stop do lado errado', 'gestao.rs', 'p.stop_pts.is_some_and(|x| x > 0.0 && -favor >= x)', 'p.stop_pts.is_some_and(|x| x > 0.0 && favor >= x)'),
 ('trailing nao arma', 'gestao.rs', 'self.trail_armado |= self.melhor >= g;', 'let _ = g;'),
 ('piso arma ja', 'gestao.rs', 'self.piso_armado = toca(p.piso_ganho_reais, p.piso_ganho_pts);', 'self.piso_armado = true;'),
 ('reinicio esquece a trava', 'estado.rs', 'n.trava = motivo(j.get("trava"));', 'n.trava = None;'),
 ('slot cruzou nao fecha a sobra', 'mesa.rs', 'agora - quando <= prazo && ', 'false && '),
 ('slot cruzou vale para sempre', 'mesa.rs', 'agora - quando <= prazo && ', ''),
 ('auditoria cruzamento sem a espera da ponte', 'mesa.rs', 'DE_FORA + 350 * MS', '300 * MS'),
 ('auditoria cancelamento do caminho uma vez', 'nucleo.rs', 'c.cancela = agora + 10 * S;', 'c.cancela = Ns::MAX;'),
 ('auditoria o livro derruba o motor', 'vivo.rs', '!matches!(x.0, "livros" | "ofertas") && x.1.is_finished()', 'x.1.is_finished()'),
 ('auditoria o livro nao tenta de novo', 'vivo.rs', 'while let Err(e) = faz() {', 'if let Err(e) = faz() {'),
 ('slot conta trocada', 'estado.rs', 'n.reprovado[d as usize] = x.get("reprovado").sim();', 'n.reprovado[0] = x.get("reprovado").sim();'),
 ('slot perde a historia', 'estado.rs', 'n.historia[d as usize] = antes_de_hoje(x.get("historia"));', ''),
 ('slot sem regua', 'nucleo.rs', 'd.ficha().is_some_and(|f| f.regua.desliga(&self.historia[i]))', 'false'),
 ('slot 20 pregoes', 'slots.rs', 'h.len() >= pregoes && ultimos < 0.0', 'false'),
 ('reinicio deixa o sinal', 'mesa.rs', 'if g.orfa || self.dono.is_some_and(Dono::sinal) {', 'if g.orfa {'),
 ('encerra sem fechar', 'comandos.rs', 'w.n.fechar_tudo(w.agora, Motivo::Operador, w.out, w.fatos);\n                    }\n                    w.n.depois', '}\n                    w.n.depois'),
 ('encerra antes da corretora', 'comandos.rs', 'if w.n.quieto(!d.com_posicao) {', 'if true {'),
 ('troca com ordem viva', 'comandos.rs', 'if !ao_fechar && !w.n.quieto(false) {', 'if false {'),
 ('abre enquanto encerra', 'nucleo.rs', 'self.trava.is_none() && self.depois.is_none(), if', 'self.trava.is_none(), if'),
 ('a troca perde a fita', 'nucleo.rs', 'std::mem::swap(&mut self.calculo, &mut velho.calculo);', ''),
 ('sem a regua onda', 'slots.rs', 'queda >= limite || ', ''),
 ('sinal reprovado entra', 'nucleo.rs', '&& !self.reprovado.get(d).is_some_and(|r| *r)', ''),
 ('dia velho vira o dia', 'nucleo.rs', 'if dia < self.dia.max(self.preparo_dia) {', 'if dia < self.dia {'),
 ('posicao de ontem entra no resultado', 'estado.rs', 'if k.compras.0 - k.vendas.0 == k.posicao && qc + qv > 0.0 {', 'if qc + qv > 0.0 {'),
 ('execucao sem preco passa', 'ponte.rs', 'if f.executada > 0 && f.medio <= 0.0 {', 'if false {'),
 ('envio no meio vira de fora', 'ponte.rs', 'if trancar(&self.mapa).enviando || t - desde < DE_FORA {', 'if t - desde < DE_FORA {'),
 ('de fora sem espera', 'ponte.rs', 'if trancar(&self.mapa).enviando || t - desde < DE_FORA {', 'if trancar(&self.mapa).enviando {'),
 ('ordem perdida nao se procura', 'ponte.rs', 'if !self.perdidas.is_empty() {', 'if false {'),
 ('outra conta conta', 'ponte.rs', 'f.ativo.filter(|_| f.conta == self.quem)', 'f.ativo'),
 ('execucao antiga conta', 'ponte.rs', 'let antiga = f.mudou.para_ms() < self.inicio - 2000;', 'let antiga = false;'),
 ('so olhar manda', 'ponte.rs', 'let volta = if self.so_olhar {', 'let volta = if false {'),
 ('alteracao recusada fica', 'ponte.rs', 'Some((r, Pedido::Alterar { .. })) => self.diz(Evento::Alteracao(r, false)),', 'Some((_, Pedido::Alterar { .. })) => {}'),
 ('mapa: consulta apaga outro pedido', 'mapa.rs', '*atual != (r, pedido) || !matches!', '!matches!'),
 ('mapa: id antigo continua valido', 'mapa.rs', 'self.de.remove(&anterior);', ''),
 ('mapa: pedido nao registrado', 'mapa.rs', '*atual = pedido;', ''),
 ('conta: um instante do livro vale', 'mesa.rs', 'self.conta = Some(f.antes.map_or(de, |a| de.clamp(a.0.min(f.agora.0), a.1.max(f.agora.1))));', 'self.conta = Some(p);'),
 ('conta: a faixa de antes nao segura', 'mesa.rs', 'de.clamp(a.0.min(f.agora.0), a.1.max(f.agora.1))', 'de.clamp(f.agora.0, f.agora.1)'),
 ('conta: livro aberto vale', 'mesa.rs', 'self.livro_bom(agora) && self.ask - self.bid <= SPREAD_NORMAL * self.ativo.tick()', 'self.livro_bom(agora)'),
 ('conta: o livro firme nao conta', 'mesa.rs', 'if self.preco_da_conta() > 0.0 && self.livro_normal(cx.agora) {', 'if false {'),
 ('conta: negocio velho desmente o livro', 'mesa.rs', 'self.posicao != 0 && velho && antes > 0.0 && self.livro_normal(cx.agora)', 'false'),
 ('conta: a posicao nova herda o livro', 'mesa.rs', '(self.marca_livro, self.conta, self.faixa) = (None, None, None);', 'self.marca_livro = None;'),
 ('sinal sem perna com o livro alem do stop', 'mesa.rs', 'let decide = if self.op.is_some() { self.ultimo } else { self.marca() };', 'let decide = self.marca();'),
 ('fechar com zero recusa', 'comandos.rs', 'if sem { None } else { preco_limite(c, a, lado)? }', 'preco_limite(c, a, lado)?'),
 ('fita: o negocio fora de ordem apaga o sinal', 'nucleo.rs', 'self.fita = self.fita.max(n.ms.min(agora / MS));', 'self.fita = n.ms.min(agora / MS);'),
 ('fita: o negocio adiantado a renova', 'nucleo.rs', 'self.fita = self.fita.max(n.ms.min(agora / MS));', 'self.fita = self.fita.max(n.ms);'),
 ('fita: parada nao derruba o sinal', 'nucleo.rs', 'agora - self.fita * MS >= FRESCO', 'false'),
 ('fita: preco velho abre o sinal da fila', 'nucleo.rs', 'if self.atrasada(agora) {\n            self.fila_sinais = fila;', 'if false {\n            self.fila_sinais = fila;'),
 ('fita: preco velho dobra', 'nucleo.rs', 'if self.atrasada(agora) || self.pode_abrir', 'if self.pode_abrir'),
 ('sessao vira permanente', 'comandos.rs', 'self.gravar |= permanente;\n        self.tabela.insert(chave.into(), c);', 'c.permanente = c.permanente.or(c.sessao);\n        self.tabela.insert(chave.into(), c);'),
 ('slot: na troca de contrato todos operam', 'sinais.rs', '!self.preparo.troca || dono.ficha().is_some_and(|f| f.na_troca)', 'true'),
 ('slot: o preparo tarde nao chega ao calculo', 'sinais.rs', 'self.pronto = p.pronto();\n        self.preparo = p;', 'self.preparo = p;'),
 ('slot: o pedido sem a latencia', 'slots.rs', 'com_latencia(ms + 1)', 'ms'),
 ('slot: o pedido nao chega a fila', 'nucleo.rs', 'self.fila_sinais.push_back(s);\n            }', '}'),
 ('o programa de ensaio sobe o motor', 'main.rs', 'if rtrader::slots::ENSAIO {', 'if false {'),
 ("livro completo: a fila cheia nao perde", 'dll.rs', "if c.ofertas_na_fila.load(Relaxed) >= CABEM {", "if false {"),
 ("livro completo: a venda vira compra", 'dll.rs', "c.pagina(chegou, ativo, 1, venda);", "c.pagina(chegou, ativo, 0, venda);"),
 ("livro completo: a pagina nao volta a' DLL", 'dll.rs', "let _ = protegido(|| (self.f.soltar)(p, n) as i64);", ""),
 ("livro completo: a thread dele para o motor", 'vivo.rs', '!matches!(x.0, "livros" | "ofertas")', 'x.0 != "livros"'),
 ("livro completo: insiste depois de duas quedas", 'ofertas.rs', "segura: quedas >= 2", "segura: false"),
 ("livro completo: pede de novo a cada volta", 'ofertas.rs', "if quer == self.com {", "if false {"),
 ("livro completo: perde o fim da fila", 'ofertas.rs', "while let Ok(v) = de.try_recv() {", "while let Some(v) = (!fim).then(|| de.try_recv().ok()).flatten() {"),
 ("livro completo: nasce ligado", 'ajustes.rs', "livro_de_ofertas: 0,", "livro_de_ofertas: 2,"),
 ('sem sinal: a quantidade finge que mudou', 'comandos.rs', 'let mut r = Err("nao ha\' sinal no motor, e a ordem do operador diz a propria quantidade".into());', 'let mut r = Ok(J::Nulo);', LIMPO),
 ('sem sinal: avisa de sinal', 'nucleo.rs', 'if N_SINAIS > 0 {\n        fatos.push', 'if true {\n        fatos.push', LIMPO),
 ('sem sinal: a linha dos sinais fica vazia', 'retrato.rs', 'if N_SINAIS == 0 {', 'if false {', LIMPO),
 ('sem sinal: a posicao do que saiu fica', 'mesa.rs', 'if g.orfa || self.dono', 'if self.dono', LIMPO),
 ('sem sinal: a do operador fecha', 'estado.rs', '(mesma || k.posicao == 0) && dono.is_none() && !nome.is_empty()', 'mesma', LIMPO),
 ('estacao: outra maquina serve', 'estacoes.rs', 'e.maquina.eq_ignore_ascii_case(maquina.trim())', 'true || e.maquina.eq_ignore_ascii_case(maquina.trim())'),
 ('estacao: credencial de outra passa', 'estacoes.rs', 'Some(m) if m.eq_ignore_ascii_case(&e.chave) => Ok(e),', 'Some(_) => Ok(e),'),
 ('estacao: sem a marca passa', 'estacoes.rs', 'None => Err("falta a linha ESTACAO_CREDENCIAIS no arquivo de credenciais".into()),', 'None => Ok(e),'),
 ('estacao: a de dados sobe', 'estacoes.rs', 'if e.contas.is_none() {', 'if false {'),
 ('estacao: conta real no lugar da swing', 'estacoes.rs', 'Some([uma("real")?, uma("simulador")?, uma("swing")?])', 'Some([uma("real")?, uma("simulador")?, uma("real")?])'),
 ('estacao: real e simulador trocadas', 'estacoes.rs', 'Some([uma("real")?, uma("simulador")?, uma("swing")?])', 'Some([uma("simulador")?, uma("real")?, uma("swing")?])'),
 ('estacao: a mesma conta em duas', 'estacoes.rs', 'if dinheiro(x).iter().any(|c| dinheiro(&nova).contains(c)) {', 'if false {'),
 ('estacao: a swing de outra passa', 'estacoes.rs', 'vec![real, swing]', 'vec![real]'),
 ('estacao: a mesma maquina em duas', 'estacoes.rs', 'if x.maquina == nova.maquina {', 'if false {'),
 ('estacao: campo repetido passa', 'estacoes.rs', 'if repete(&j) {', 'if false {'),
 ('estacao: conta com letra passa', 'estacoes.rs', 'c.bytes().all(|b| b.is_ascii_digit()));\n                    let corretora', '!c.is_empty());\n                    let corretora'),
 ('estacao: corretora zero passa', 'estacoes.rs', 'filter(|c| (1..=99_999).contains(c))', 'filter(|c| (0..=99_999).contains(c))'),
 ('estacao: duas publicam', 'estacoes.rs', 'count() > 1 || bases > 1', 'count() > 9 || bases > 1'),
 ('estacao: duas publicam a base', 'estacoes.rs', 'count() > 1 || bases > 1', 'count() > 1 || bases > 9'),
 ('estacao: numero reaproveitado', 'estacoes.rs', 'is_none_or(|p| p <= maior)', 'is_none_or(|p| p < maior)'),
 ('estacao: formato novo passa', 'estacoes.rs', 'if inteiro(j.get("formato")) != Some(1) {', 'if inteiro(j.get("formato")).is_none() {'),
 ('estacao: sha qualquer passa', 'estacoes.rs', 'if sha.len() != 64 ||', 'if sha.is_empty() ||'),
 ('estacao: limite diferente calado', 'estacoes.rs', 'Some(la) if igual(la, v) => {}', 'Some(_) if igual(v, v) => {}'),
 ('estacao: limite que falta calado', 'estacoes.rs', 'r.extend(self.permanentes.iter()', 'let _ = (self.permanentes.iter()'),
 ('estacao: versao diferente calada', 'estacoes.rs', 'if versao != self.versao {', 'if false {'),
 ('volta: um ativo responde pelos outros', 'vivo.rs', 'havia.iter().zip(&la).all(|(h, q)| !h || *q != Some(0))', 'la.iter().any(|q| q.is_some_and(|q| q != 0))'),
 ('volta: sem resposta vale zero', 'vivo.rs', 'la.iter().all(Option::is_some) && (todas', '(todas'),
 ('volta: a que aparece tarde vem sem protecao', 'mesa.rs', 'if let Some(mut g) = self.e_a_de_antes(q) {', 'if let Some(mut g) = self.e_a_de_antes(q).filter(|_| false) {'),
 ('volta: a espera nao acaba', 'mesa.rs', 'self.de_antes.filter(|x| agora >= x.1)', 'self.de_antes.filter(|_| false)'),
 ('volta: o guardado some noutra subida', 'estado.rs', 'm.de_antes().filter(|g| m.posicao == 0 && g.medio > 0.0)', 'm.de_antes().filter(|_| false)'),
 ('volta: espera ate a que fechou', 'estado.rs', 'k.posicao == 0 && k.compras.0 + k.vendas.0 <= eram', 'k.posicao == 0'),
 ('volta: a execucao nao conta a de antes', 'mesa.rs', '.filter(|x| self.posicao == 0 && x.0.medio > 0.0)?', '.filter(|_| false)?'),
 ('volta: o que ja executou conta de novo', 'mesa.rs', 'executada: h.executada, medio: h.medio,', 'executada: 0, medio: 0.0,'),
 ('volta: esquece que ja pediu o cancelamento', 'mesa.rs', 'cancelar: Pedido::Feito(agora), cancelar_desde: agora', 'cancelar: Pedido::Nenhum, cancelar_desde: agora'),
 ('volta: nao insiste no cancelamento', 'mesa.rs', 'ouvida: agora, expira: agora,', 'ouvida: agora, expira: Ns::MAX,'),
 ('volta: a que ja acabou volta', 'vivo.rs', '.filter(|f| estado(f.estado) == Some(EstadoOrdem::Viva))?;', '?;'),
 ('volta: papel trocado', 'vivo.rs', '(true, ..) => Papel::Stop,', '(true, ..) => Papel::Alvo,'),
 ('ordens: reducao pelo silencio', 'ponte.rs', '(feita || f.qtd <= qtd && (self.agora)()', '(feita || (self.agora)()'),
 ('ordens: a perna que nao desce fica', 'mesa.rs', 'o.descendo.is_some_and(|t| agora - t >= NAO_DESCE)', 'false'),
 ('ordens: vende o que ja fechou', 'mesa.rs', ' && !self.outro_ja_fechou(agora)', ''),
 ('ordens: leitura velha segura a saida', 'mesa.rs', 'agora - t < 3 * S && t.saturating_sub', 't.saturating_sub'),
 ('ordens: leitura colada na execucao segura', 'mesa.rs', 't.saturating_sub(self.ultima_execucao) >= CARENCIA', 'true'),
 ('ordens: leitura maior segura a saida', 'mesa.rs', 'q * self.posicao.signum() < self.posicao.abs()', 'q != self.posicao'),
 ('semana: espera o WIN', 'nucleo.rs', 'let hoje = self.dia.max(self.contas_de);', 'let hoje = self.dia;'),
 ('alterar: o aumento nao se confere', 'nucleo.rs', 'if abre > 0 {\n            self.pode_abrir', 'if false {\n            self.pode_abrir'),
 ('alterar: a que fecha conta como abertura', 'nucleo.rs', 'let abre = (para - fecha).max(0) - (de - fecha).max(0);', 'let abre = para - de + 0 * fecha;'),
 ('alterar: o aumento nao conta na exposicao', 'nucleo.rs', 'self.mesas[a as usize].cresceu(r, para - de);', 'let _ = r;'),
 ('alterar: menos do que ja executou', 'ponte.rs', 'if qtd.is_some() && nova <= f.executada {', 'if false {'),
 ('alterar: recusado continua contando', 'ponte.rs', 'self.diz(Evento::NaBolsa(r, x.f.qtd, x.f.preco, x.f.disparo.max(0.0)));', 'let _ = r;'),
 ('alterar: quantidade zero passa', 'comandos.rs', 'if qtd.is_some_and(|q| q <= 0) {', 'if false {'),
 ('rajada: abre com o preco velho', 'nucleo.rs', 'let velho = agora - n.ms * MS > VELHO || n.ms < self.hora[*a as usize];', 'let velho = false;'),
 ('rajada: fora de ordem abre', 'nucleo.rs', 'agora - n.ms * MS > VELHO || n.ms < self.hora[*a as usize];', 'agora - n.ms * MS > VELHO;'),
 ('rajada: avisa a cada negocio', 'nucleo.rs', 'if velho != j.esperando {', 'if velho {'),
 ('cotacao: um negocio velho basta', 'vigia.rs', '2 * velhos > n;', 'velhos > 0;'),
 ('cotacao: poucos negocios bastam', 'vigia.rs', 'n >= POUCOS && ', ''),
 ('cotacao: avisa a cada volta', 'vigia.rs', 'if self.calou.is_some() || t - desde < CALADO {', 'if t - desde < CALADO {'),
 ('cotacao: o leilao conta como silencio', 'vigia.rs', 'ultimo.max(*self.vale.get_or_insert(t))', 'ultimo.max(0 * *self.vale.get_or_insert(t))'),
 ('cotacao: todo negocio e velho', 'entrega.rs', '(atraso > VELHO) as u32', '(atraso > 0) as u32'),
 ('medida: decidindo nao se mede', 'motor.rs', 'DECIDINDO.mais(agora() - t, t, que);', 'let _ = que;'),
 ('medida: a conta nao recomeca', 'motor.rs', 'self.ns.store(0, Relaxed);', ''),
 ('medida: fica a ultima e nao a pior', 'motor.rs', 'if ns > self.ns.load(Relaxed) {', 'if true {'),
 ('gravacao: sem quem grave, calado', 'dll.rs', 'c.ofertas_sem_quem.fetch_add(1, Relaxed);', ''),
 ('gravacao: excecao vira livro vazio', 'dll.rs', 'falhas.fetch_add(1, Relaxed);\n            None', 'falhas.fetch_add(1, Relaxed);\n            Some(0)'),
 ('gravacao: a thread parada se diz sem parar', 'vivo.rs', ' && !ditas.contains(&x.0)', ''),
 ('gravacao: a falta se repete', 'vivo.rs', 'sao[i] > antes[i]', 'sao[i] > 0'),
 ('gravacao: pagina ruim calada', 'ofertas.rs', 'PAGINAS_RUINS.fetch_add(1, Relaxed);', ''),
 ('renovar: a posicao conta da pior', 'ofertas.rs', 'let k = n - p;', 'let k = p;'),
 ('renovar: a compra na ordem da venda', 'ofertas.rs', 'if o.lado == 0 { pior <= melhor }', 'if o.lado == 1 { pior <= melhor }'),
 ('renovar: so olha a de cima', 'ofertas.rs', '(k == 0 || em_ordem(l[k - 1], o.preco)) && ', ''),
 ('renovar: so olha a de baixo', 'ofertas.rs', ' && (k == n || em_ordem(o.preco, l[k + 1]))', ''),
 ('renovar: a posicao que nao existe passa', 'ofertas.rs', '            _ => false,\n        };\n        if !certa', '            _ => true,\n        };\n        if !certa'),
 ('renovar: o negocio leva uma so', 'ofertas.rs', 'l.truncate(n - 1 - p);', 'l.remove(n - 1 - p);'),
 ('renovar: torta, segue enchendo a memoria', 'ofertas.rs', 'if self.tortas >= TORTAS {\n            return;', 'if false {\n            return;'),
 ('renovar: a hora e a da ultima', 'ofertas.rs', 'if self.tortas == 1 {', 'if true {'),
 ('renovar: o livro inteiro soma ao velho', 'ofertas.rs', 'l.clear();\n            self.acabou', 'self.acabou'),
 ('renovar: o livro inteiro nao desentorta', 'ofertas.rs', 'self.tortas = 0;', ''),
 ('renovar: um lado so ja vale', 'ofertas.rs', 'if self.acabou == [true; 2] {', 'if true {'),
 ('renovar: a fila de um e a de todos', 'ofertas.rs', 'self.filas.get_mut(o.casa as usize)', 'self.filas.get_mut(0)'),
 ('renovar: o preco teorico entra na fila', 'ofertas.rs', '.filter(|_| o.acao < INTEIRO)', ''),
 ('renovar: pede com posicao aberta', 'ofertas.rs', 'if !parada {', 'if false {'),
 ('renovar: pede a cada volta', 'ofertas.rs', 'if self.vezes > 0 && t - self.pedido < ENTRE_PEDIDOS {', 'if false {'),
 ('renovar: insiste para sempre', 'ofertas.rs', 'if self.vezes >= VEZES || self.no_dia >= NO_DIA {', 'if self.no_dia >= NO_DIA {'),
 ('renovar: sem limite na subida', 'ofertas.rs', 'if self.vezes >= VEZES || self.no_dia >= NO_DIA {', 'if self.vezes >= VEZES {'),
 ('renovar: uma oferta torta ja pede', 'ofertas.rs', 'if f.tortas < TORTAS {', 'if f.tortas == 0 {'),
 ('renovar: outro arquivo parece livro novo', 'ofertas.rs', 'let veio = f.inteiros > self.vistos;', 'let veio = f.inteiros != self.vistos;'),
 ('renovar: quem pede nao ve a fila', 'ofertas.rs', 'arq.as_ref().map_or(&nenhuma, |a| &a.filas)', '&nenhuma'),
 ('renovar: assina sem largar', 'dll.rs', 'if assinado.load(Relaxed) {\n            codigo', 'if false {\n            codigo'),
 ('renovar: esquece que assinou', 'dll.rs', 'assinado.store(true, Relaxed);', ''),
 ('renovar: a ordem viva nao conta', 'retrato.rs', ' && m.pernas.is_empty() && !m.saindo', ' && !m.saindo'),
 ('renovar: a posicao nao conta', 'retrato.rs', 'm.posicao == 0 && m.pernas.is_empty() && !m.saindo', 'm.pernas.is_empty() && !m.saindo'),
 # 1.3.3: no dia do vencimento, o dolar passa ao contrato seguinte
 ('vencimento: o dolar fica no que vence', 'conta.rs', "== hoje && (a != Ativo::Wdo || v.len() > 1);", "== hoje && a != Ativo::Wdo;"),
 ('vencimento: troca na vespera', 'conta.rs', "let troca = v.first()?.1 == hoje &&", "let troca = v.first()?.1 <= hoje + 1 &&"),
 ('vencimento: o dolar sem o seguinte nao sobe', 'conta.rs', "== hoje && (a != Ativo::Wdo || v.len() > 1);", "== hoje;"),
 ('vencimento: ninguem troca', 'conta.rs', "v.get(usize::from(troca))", "v.first()"),
 ('vencimento: fica no que vence sem dizer', 'conta.rs', "match (troca, vence == hoje) {", "match (troca, false) {"),
]


def rodar(k_item):
    k, (nome, arq, a, b, *onde) = k_item
    casa = TRABALHO / f'c{k % 2}'
    alvo = casa / 'src' / arq
    limpo = (TRABALHO / 'limpo' / arq).read_text(encoding='utf-8')
    if limpo.count(a) < 1:
        return nome, 'NAO ACHEI O TRECHO', 0
    alvo.write_text(limpo.replace(a, b, 1), encoding='utf-8', newline='\n')
    t = time.time()
    try:
        r = subprocess.run(['cargo', 'test', '--no-fail-fast', '-j', '2', *(['--test', 'regras', '--test', 'caos'] if onde else ['--features', 'ensaio', '--lib', '--test', 'regras', '--test', 'caos', '--test', 'estacoes'])], cwd=casa, capture_output=True, text=True,
                           encoding='utf-8', errors='replace', timeout=180, env={**os.environ, 'RUSTFLAGS': '-Awarnings', 'CAOS': '300', 'CARGO_TARGET_DIR': str(casa / 'target')})
        saida = r.stdout + r.stderr
        if 'could not compile' in saida:
            res = 'NAO COMPILA ' + next((l for l in saida.splitlines() if l.startswith('error')), '')
        else:
            falhas = sorted({l.split()[1] for l in saida.splitlines() if l.startswith('test ') and l.endswith('FAILED')})
            if r.returncode == 0:
                res = '*** SOBREVIVEU ***'
            elif falhas:
                res = f"percebido por {len(falhas)}: {', '.join(falhas)[:110]}"
            else:
                res = f"INCONCLUSIVO (cargo saiu com {r.returncode}, sem teste identificado)"
    except subprocess.TimeoutExpired:

        res = 'INCONCLUSIVO (tempo esgotado)'
    alvo.write_text(limpo, encoding='utf-8', newline='\n')
    return nome, res, time.time() - t


def main():
    if sys.argv[1:] == ["--conferir"]:
        faltam = [nome for nome, arq, a, *_ in M if not a or a not in (RAIZ / "src" / arq).read_text(encoding="utf-8")]
        if faltam:
            sys.exit("Trechos ausentes: " + ", ".join(faltam))
        print(f"{len(M)} alvos encontrados (somente conferencia, sem executar mutacoes)")
        return
    quais = [m for m in M if m[2] and (len(sys.argv) < 2 or any(x in m[0] for x in sys.argv[1:]))]
    # o que se quebra e' a foto de agora: da' para mexer no codigo enquanto isto roda
    shutil.rmtree(TRABALHO / 'limpo', ignore_errors=True)
    shutil.copytree(RAIZ / 'src', TRABALHO / 'limpo')
    for c in ('c0', 'c1'):
        casa = TRABALHO / c
        for p in ('src', 'tests', 'docs'):
            shutil.copytree(RAIZ / p, casa / p, dirs_exist_ok=True)
        for p in ('Cargo.toml', 'FUNCOES.md', 'subir.bat'):
            shutil.copy(RAIZ / p, casa / p)
    for onde in ([], [LIMPO]):
        sem = rodar((0, (' '.join(['SEM QUEBRA', *onde]), 'tipos.rs', 'pub', 'pub', *onde)))
        print(f'{sem[0]:36} {sem[2]:5.0f} s  {sem[1]}', flush=True)
        if 'SOBREVIVEU' not in sem[1]:
            sys.exit('os testes ja falham sem quebra nenhuma: o resultado nao valeria nada')
    filas = [[], []]
    for k, m in enumerate(quais):
        filas[k % 2].append((k, m))
    with ThreadPoolExecutor(2) as ex:
        def uma(x):
            nome, res, s = rodar(x)
            print(f'{nome:36} {s:5.0f} s  {res}', flush=True)
        list(ex.map(lambda f: [uma(x) for x in f], filas))


main()
