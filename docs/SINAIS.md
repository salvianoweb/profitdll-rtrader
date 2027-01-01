# Sinais

Um sinal é a parte que decide sozinha quando entrar. **Nenhum vem incluído**, e contribuição com estratégia não é aceita. O encaixe está pronto para o seu.

Você escreve só a parte que diz "compre" ou "venda". O resto é do motor: as [15 travas](PROTECOES.md#as-15-travas-de-uma-ordem-nova), o envio, o stop, o alvo, o trailing, a zeragem e a conta do dia.

## As regras de todo sinal

Elas são do motor, e valem para qualquer sinal que você encaixar:

- Opera **só o WIN**, um sinal por vez.
- O pedido vale **60 segundos**. Se não puder entrar nesse tempo, é descartado, e o registro diz por quê.
- No máximo **3 operações por dia** para cada sinal, e ele para na primeira que deixar o dia dele positivo.
- **O motor dobra a posição uma vez** se o preço andar contra até a metade do stop. O stop não muda de lugar: com a dobra, a perda no stop é de uma vez e meia a de um lote só.
- Tudo é zerado às 17:30.
- As distâncias são frações da **unidade do dia**: a mediana da amplitude dos 20 pregões anteriores.

Se a dobra não serve para você, mude `Operacao::passo`, em `src/gestao.rs`.

## Passo 1: o arquivo do sinal

O exemplo compra quando o preço passa da máxima da primeira meia hora e vende quando passa da mínima. **Serve para mostrar o encaixe, não para ganhar dinheiro.** Ele foi compilado, testado e tocado em pregões reais.

Crie `src/slots/rompimento.rs`. O nome do arquivo é o nome do sinal em todo lugar. Use um nome sem `_`, senão os comandos de horário não o encontram:

```rust
//! Exemplo de sinal: o rompimento da primeira meia hora. Existe para ensinar como se escreve um; nao foi estudado e nao e' para operar.
//! Compra no primeiro negocio acima da maxima de 09:00 a 09:30, vende no primeiro abaixo da minima. Uma vez por lado, ate' as 16:00.

use crate::gestao::Receita;
use crate::sinais::Sinal;
use crate::slots::{Calculo, Dia, Ficha, Regua};
use crate::tipos::{Lado, Ms, Negocio};

pub static FICHA: Ficha = Ficha {
    // fracoes da unidade do dia (a mediana da amplitude dos 20 pregoes anteriores)
    saida: Receita { stop: 0.10, alvo: 0.20, gatilho: 0.10, recuo: 0.05, segue: None },
    regua: Regua::Onda { queda: 1000.0, pregoes: 20 },
    na_troca: false,
    novo: |_| Box::new(Rompimento::default()),
};

const MIN: Ms = 60_000;
const ABRE: Ms = 9 * 60 * MIN;
const FORMOU: Ms = ABRE + 30 * MIN;
const PARA: Ms = 16 * 60 * MIN;

#[derive(Default)]
struct Rompimento {
    /// a maxima e a minima da primeira meia hora
    faixa: Option<(f64, f64)>,
    /// ja' pediu neste lado hoje?
    comprou: bool,
    vendeu: bool,
}

impl Calculo for Rompimento {
    fn negocio(&mut self, n: &Negocio, dia: &Dia, out: &mut Vec<Sinal>) {
        let hora = n.ms - dia.zero;
        if (ABRE..FORMOU).contains(&hora) {
            self.faixa = Some(self.faixa.map_or((n.preco, n.preco), |(a, b)| (a.max(n.preco), b.min(n.preco))));
            return;
        }
        // sem a faixa inteira ou sem o preparo da manha, nao ha' sinal hoje
        let Some((max, min)) = self.faixa else { return };
        if !dia.pronto || !(FORMOU..PARA).contains(&hora) {
            return;
        }
        if n.preco > max && !self.comprou {
            self.comprou = true;
            dia.pedir(out, n.ms, Lado::Compra, 0);
        } else if n.preco < min && !self.vendeu {
            self.vendeu = true;
            dia.pedir(out, n.ms, Lado::Venda, 0);
        }
    }
}
```

**A ficha** diz como ele sai:

| campo | o que é | no exemplo |
|---|---|---|
| `stop` | a distância do stop, em frações da unidade do dia | 0,10: com unidade de 3.000 pontos, 300 |
| `alvo` | a distância do alvo | 0,20: 600 pontos |
| `gatilho` | o ganho que liga o trailing | 0,10: 300 pontos |
| `recuo` | quanto o trailing deixa voltar | 0,05: 150 pontos |
| `segue` | no alvo, com o dia do sinal positivo, não fecha: segue com este recuo. `None` fecha | `None` |
| `regua` | quando o sinal sai. `Onda`: o motor o desliga sozinho, entre um pregão e outro, pela queda em R$ ou pela soma dos últimos pregões. `Operacoes`: só mede, e quem desliga é você | queda de R$ 1.000 ou 20 pregões negativos |
| `na_troca` | opera no dia em que o WIN troca de contrato? | não |
| `novo` | cria o cálculo de um dia novo | sempre zerado |

**O cálculo** é chamado a cada negócio do WIN:

| o que o sinal recebe | o que é |
|---|---|
| `n.ms`, `n.preco`, `n.qtd` | a hora, o preço e a quantidade do negócio |
| `n.tipo` | 2 = agressão de compra, 3 = de venda; o leilão não chega aqui |
| `n.comprador`, `n.vendedor` | as corretoras |
| `dia.zero` | a meia-noite do dia: `n.ms - dia.zero` é a hora |
| `dia.pronto` | o preparo da manhã chegou. **Sem ele, não peça entrada** |
| `dia.preparo.u` | a unidade do dia, em pontos |
| `dia.preparo.fechamentos` | os fechamentos de 1 minuto dos 2 pregões anteriores |
| `dia.fechou` | os fechamentos de 1 minuto de hoje, até aqui |
| `dia.pedir(out, ms, lado, prazo)` | pede a entrada. `prazo` é quanto a operação pode durar; 0 é sem prazo |

## Passo 2: a linha na lista

Em `src/slots.rs`, na lista do motor que opera (a que vem vazia, `slots! {}`):

```rust
slots! {
    rompimento Rompimento,
}
```

A ordem da lista é a da vez, quando dois sinais pedem juntos.

## Passo 3: o teste

Crie `tests/rompimento.rs`. Um teste bom diz quando entra, quando **não** entra e a que hora:

```rust
//! O sinal de exemplo, sozinho: o que entra, o que nao entra e a hora.
#![cfg(not(feature = "ensaio"))]
use rtrader::ciclo::MINUTOS;
use rtrader::sinais::{Preparo, Sinais, Sinal};
use rtrader::tipos::{Lado, Ms, Negocio};

const ZERO: Ms = 1_797_217_200_000; // 14/12/2026 00:00
fn as_(h: i64, m: i64) -> Ms { ZERO + (h * 60 + m) * 60_000 }

fn dia(pronto: bool, negocios: &[(Ms, f64)]) -> Vec<Sinal> {
    let p = if pronto { Preparo { u: 3000.0, fechamentos: vec![166_000.0; 2 * MINUTOS], troca: false } } else { Preparo::default() };
    let (mut s, mut out) = (Sinais::novo(ZERO, p), vec![]);
    // um negocio por segundo, no ultimo preco: o relogio do motor segura o que salta no tempo ate' outros confirmarem
    let (mut t, mut p) = negocios[0];
    for &(ms, preco) in negocios {
        while t < ms {
            s.negocio(&Negocio { ms: t, preco: p, qtd: 1, tipo: 2, ..Default::default() }, &mut out);
            t += 1000;
        }
        p = preco;
    }
    s.negocio(&Negocio { ms: t, preco: p, qtd: 1, tipo: 2, ..Default::default() }, &mut out);
    out
}

const FAIXA: [(i64, i64, f64); 3] = [(9, 1, 166_000.0), (9, 10, 166_400.0), (9, 29, 165_800.0)];
fn com(resto: &[(Ms, f64)]) -> Vec<(Ms, f64)> { FAIXA.iter().map(|&(h, m, p)| (as_(h, m), p)).chain(resto.iter().copied()).collect() }

#[test]
fn compra_acima_da_maxima_e_vende_abaixo_da_minima_uma_vez_cada() {
    let v = dia(true, &com(&[(as_(9, 40), 166_400.0), (as_(9, 41), 166_405.0), (as_(9, 42), 166_450.0), (as_(11, 0), 165_795.0), (as_(11, 1), 165_000.0)]));
    assert_eq!(v.iter().map(|s| (s.decisao, s.lado)).collect::<Vec<_>>(), [(as_(9, 41), Lado::Compra), (as_(11, 0), Lado::Venda)]);
}

#[test]
fn nao_pede_antes_da_faixa_depois_das_16h_nem_sem_o_preparo() {
    assert!(dia(true, &com(&[(as_(16, 0), 170_000.0)])).is_empty(), "depois das 16h");
    assert!(dia(true, &[(as_(10, 0), 166_000.0), (as_(10, 1), 170_000.0)]).is_empty(), "sem a faixa");
    assert!(dia(false, &com(&[(as_(9, 41), 170_000.0)])).is_empty(), "sem o preparo");
}
```

Depois, estrague o sinal de propósito (troque `>` por `>=`) e veja o teste falhar. Se ele não falhar, não está provando nada.

**Apague os testes do motor sem sinal.** O projeto sai de fábrica sem sinal, e um bloco de testes cobra isso. Com o primeiro sinal na lista, `tests/regras.rs` **deixa de compilar** (`expected an array with a size of 2, found one with a size of 1`). Apague o bloco `mod limpo`, que começa em "O programa que opera: nenhum sinal, so' o manual". Os outros testes continuam valendo, e passam.

```
cargo test --release --features ensaio
cargo test --release
cargo build --release
target\release\rtrader.exe slots
```

O último comando tem de mostrar `rompimento onda 1000 20`.

## Passo 4: tocar pregões gravados

```
rtrader fita --estudo --historia historia.txt pregao.fita
rtrader fita --historia historia.txt pregao.fita
```

- `--estudo` sai pelo preço do negócio, como um estudo faz. Sem ele, a corretora simulada tem espera e ordens na bolsa, como ao vivo.
- **A história** (`historia.txt`) tem um pregão por linha. O motor acrescenta um por dia que vê inteiro. São precisos 10 pregões para haver unidade do dia. A rotina que baixa essa história não faz parte do repositório.
- **Use uma cópia da história:** cada pregão tocado entra nela.

Uma operação aparece assim:

```
20261201 todos rompimento venda 09:57:10.578 180077.5 -> 10:00:19.665 179497.5 alvo dobra None R$ 115.50
```

Compare com o seu estudo, **operação por operação**: o lado, a hora, o preço e o motivo da saída. Se uma não bate, descubra por quê antes de seguir.

## Passo 5: ligar

1. **Ele sobe ligado.** Um sinal na lista opera já na primeira subida. Para subir desligado, ponha antes `sinal_ligado|rompimento=0` em `dados\permanentes.txt`.
2. Comece no **simulador**, por semanas.
3. Para desligar com o motor no ar:

```json
{"acao": "definir_parametro_agente", "nome": "sinal_ligado_rompimento", "valor": false, "permanente": false}
```

Sem o `"permanente": false`, este comando vale também nos outros dias.

O sinal só opera em dia que o motor viu desde o começo. Se subir no meio do pregão, o registro diz que ele não opera hoje. Quando um pedido não entra, a linha `SINAL_BARRADO` diz o motivo.

## Os erros mais comuns

| o erro | o que acontece |
|---|---|
| testar com um negócio por minuto | o relógio do motor segura o que salta mais de 60 segundos até 5 outros confirmarem: o sinal não vê nada. Use uma fita contínua |
| não olhar `dia.pronto` | a unidade do dia ainda não existe, e as distâncias não valem |
| pedir em todo negócio enquanto a condição vale | o sinal entra de novo logo que sai. Guarde que já pediu |
| gravar em disco, ler arquivo ou fazer conta pesada dentro de `negocio` | atrasa tudo: ela roda a cada negócio, na linha que decide. Foi assim que um motor anterior chegou a 941 segundos de atraso |
| usar o preço do próximo negócio | o estudo fica bonito e não se repete ao vivo |
| esquecer a dobra | o estudo sem ela não é o que o motor faz |
