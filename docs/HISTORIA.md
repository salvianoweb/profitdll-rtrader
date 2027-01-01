# O preço na tela tinha quinze minutos

Nada avisava. O gráfico andava, o motor decidia, e o último negócio que ele tinha visto era de 941 segundos antes. Esta é a história de como isso se resolveu, com o código que deu errado e as vezes em que culpamos quem não tinha culpa.

O pior atraso do mini-índice que medimos em cada dia, em setembro de 2026:

```
11/09  ████████████████████████████████████████  941 s
22/09  ████                                       91 s
23/09  █████                                     108 s
24/09  ▌                                          10 s
25/09  ███████████                               250 s
28/09  ▏                                         3,7 s
```

**Partes:** [O começo](#receber-decidir-mandar-parecia-simples) · [A DLL](#o-código-que-dava-número-errado-sem-dar-erro) · [O atraso](#a-caça-ao-atraso) · [A descoberta](#o-teto-caía-duzentas-vezes-e-a-nossa-fila-parecia-vazia) · [A solução](#a-solução-em-três-dias) · [Os fantasmas](#resolvido-o-grande-apareceram-os-pequenos) · [Rajada de ordens](#cinquenta-contratos-em-um-segundo) · [Rust](#por-que-recomeçar-do-zero) · [Os nossos defeitos](#o-motor-novo-também-errou) · [As provas](#o-mais-difícil-foi-descobrir-que-a-prova-mentia) · [Hoje](#o-programa-virou-1-do-caminho) · [O seu sinal](#o-encaixe-está-pronto-para-o-seu-sinal) · [O que falta](#o-que-ainda-não-está-provado)

## Receber, decidir, mandar. Parecia simples

O RTrader é um motor de operação para o mini-índice, o mini-dólar e o Bitcoin futuro da B3. Os dados e as ordens passam pela **ProfitDLL**, a biblioteca da Nelogica para Windows. O primeiro motor foi escrito em Python.

O que ninguém conta antes:

- No minuto da abertura, chegam **milhares de avisos por segundo**.
- Tudo vem **numa fila só**: negócio, livro de ofertas, ordem e posição. Quem demora em um aviso atrasa todos.
- Quando o dado atrasa, **o preço continua parecendo bom**. Só é velho.

## O código que dava número errado sem dar erro

As declarações do manual são em Delphi, e nós usávamos Python. Um campo com o tamanho errado do nosso lado não quebra nada. Só entrega outra coisa.

Tudo o que segue foi visto de fora, usando a DLL: as funções do manual dela, os valores que chegam e o log que ela grava. Não houve engenharia reversa, e a DLL não é fornecida aqui.

### A redução de 1 contrato que virou 4 bilhões

O manual diz que a quantidade no aviso do livro tem 64 bits. A DLL entrega 32.

```python
# como manda o manual
nQtd = c_int64      # -1 chega como 4.294.967.295

# como funciona
nQtd = c_int        # chega -1
```

### O endereço que não cabia

Quatro bytes para um campo de oito, e um byte para uma resposta de quatro. Funcionava por sorte: o valor era sempre zero.

```python
# errado
WINFUNCTYPE(c_bool, POINTER(Ordem), c_long)

# certo
WINFUNCTYPE(c_int, POINTER(Ordem), c_void_p)
```

### O módulo que quebrava o do lado

Em Python, `ctypes.windll` guarda um objeto só para o processo inteiro. Duas partes do programa configuraram a mesma função do Windows, e a última venceu. Foram **2.659 erros em 22 minutos**, justo no detector de travamentos.

```python
ctypes.windll.psapi      # de todo mundo
ctypes.WinDLL("psapi")   # só nosso
```

### As respostas que enganam

| O que chega | O que parece | O que é |
|---|---|---|
| `NL_NO_POSITION` | falha | posição zero |
| a posição de `WINFUT`, tudo zero | conta zerada | o apelido não serve, precisa do contrato do mês |
| a conexão de ordens caiu | caiu tudo | caiu uma corretora, e o aviso não diz qual |

### O livro que não se remontava

Tentamos remontar o livro somando as mudanças que chegam. Dos quatro jeitos possíveis, o melhor acertou **39% dos níveis** e errou o topo em mais de 11 mil pontos. A saída foi ler o livro já pronto dentro da DLL. Guarde essa decisão: ela salva o motor mais adiante.

## A caça ao atraso

### 1º de setembro: o primeiro susto

Seis dias antes, o atraso entre a bolsa e o motor era de até 0,1 segundo. Naquela tarde, metade dos negócios chegava com até 4,6 segundos, e o pior 1% passava de 19,7. Na primeira hora do pregão, a metade passava de **88 segundos**.

Tudo indicava que a DLL ficava congelada por quase metade do pregão. Aceitamos. **Estava errado**, e levamos 25 dias para saber.

### 11 de setembro: 941 segundos

Às 11:47, o último preço processado era de quinze minutos antes. O motor já tinha jogado fora **1,13 milhão de negócios** tentando alcançar o presente.

Culpamos a DLL de novo. Quem operava discordou: “logo que eu reiniciei voltou a 0 ms, portanto temos um problema interno”. Tínhamos. O defeito, em resumo:

```python
def decidir(negocio):
    if sinal_ativo:
        registrar_em_disco(junta_o_estado_de_tudo())   # a cada negócio
        pedir_entrada()                                # barrada pelo limite de risco
```

Com a entrada barrada, o sinal tomava a mesma decisão em todo negócio e gravava em disco todas as vezes. Foram 87.574 linhas num dia. Cada negócio custava 50 milésimos, **125 vezes** o normal.

### 14 de setembro: a linha de execução que morria calada

A decisão parou oito vezes num dia. Numa delas, foram 48 minutos com posição aberta. Fizemos três correções, todas por suposição, todas na direção da DLL. Não adiantou.

A resposta estava no console desde a manhã, e ninguém tinha lido:

```
RuntimeError: deque mutated during iteration
```

```python
# errado: percorre a fila enquanto chega negócio nela
for item in fila:
    ...

# certo: lê por posição
for i in range(n):
    item = fila[i]
```

Ela não estava presa. Estava **morta**. E esse trecho tinha entrado três dias antes, como correção do atraso.

### 22 de setembro: a porta do lado

Nos dez minutos depois do leilão, metade dos negócios chegava com mais de 32 segundos, e a fila do nosso lado estava vazia. Não havia o que pular. Mas o programa de tela seguia ao vivo, porque ele mostra o estado atual em vez de consumir negócio por negócio. Comparamos as duas fontes no mesmo atraso:

| De onde vem o preço | Erro médio | Pior |
|---|---:|---:|
| fila de negócios | 264 pontos | 995 |
| **livro lido na hora** | **12 pontos** | **38** |

O preço que decide passou a vir do livro quando o último negócio está velho.

### 23 de setembro: o pior dia

Na abertura, metade dos negócios chegou com mais de um minuto de atraso. O motor ficou **750 segundos** sem liberar entrada e recusou 39.325 negócios por serem velhos.

## O teto caía duzentas vezes, e a nossa fila parecia vazia

O Python executa uma coisa por vez, por causa de uma trava interna, o GIL. Cada aviso da DLL esperava a vez. Este é o mesmo aviso, chamado por uma linha de execução do Windows, com o Python parado e com ele ocupado:

```
linhas do Python ocupadas                        avisos por segundo
nenhuma  ████████████████████████████████████████  35.651
1        █▍                                         1.203
2        ▌                                            526
4        ▏                                            174
```

O excesso virava fila **dentro da DLL**, antes do nosso relógio. Por isso todo instrumento nosso dizia que estava tudo bem.

## A solução, em três dias

### 24 de setembro: resolvemos metade e erramos a outra

A abertura liberou em 3 segundos. Medimos por dentro: 12.349 avisos por segundo no pico, e 84% dos avisos da abertura eram livro. Fomos dimensionar a solução e escolhemos a parede errada. A recepção estava no limite, mas quem faltava era o **processamento**: dava conta de 172 negócios por segundo, contra 4.110 no pico.

### 25 de setembro: uma mensagem de 250 segundos

A DLL ficou quatro minutos entregando uma única mensagem de livro, e nenhum negócio passou. O gatilho foi nosso: um relatório rodando na mesma máquina, com o motor no ar. Na abertura do mesmo dia, o programa inteiro parou por 22 segundos.

### 26 de setembro: a prova estava no disco o tempo todo

A DLL registra as entregas que demoram. Uma delas tinha levado 28,5 segundos, e nós lemos 28 milésimos, por causa do ponto que separa o milhar.

Era a resposta para o dia 1º. A DLL não congelava. **Ela estava presa dentro do nosso código**, esperando a resposta de um aviso. Um deles, naquele dia, levou 2.404 segundos.

A parada de 22 segundos tinha outra causa. Uma tarefa agendada do Windows nasce com prioridade baixa, e o sistema tira da memória um programa assim, mesmo com memória sobrando. Um programa de teste, depois de quatro minutos:

| Como ele sobe | Antes | Depois |
|---|---:|---:|
| à mão | 844 MB | 844 MB |
| **pela tarefa agendada** | **844 MB** | **283 MB** |

Na hora da abertura, o motor tinha de ser lido do disco de volta. Das 25 aberturas que conferimos, 19 estavam assim.

### Naquela noite: a recepção sai do Python

Escrevemos em Rust só a parte que atende a DLL. Ela copia o aviso e volta, sem esperar o Python e sem jogar nada fora. No ensaio, com 18.600 avisos por segundo e a máquina ocupada:

| | Entregou por segundo | Atraso no fim |
|---|---:|---:|
| em Python | 3.777 | 31,4 s |
| **em Rust** | **18.552** | **0,02 s** |

No pregão seguinte, com pico de 19.521 avisos por segundo, o maior atraso depois do leilão foi de **1,4 segundo**, e a abertura liberou no mesmo segundo.

## Resolvido o grande, apareceram os pequenos

### A DLL que congela inteira

No meio das inscrições, ela parou de responder. Foram **685 segundos** com o motor no ar, cego. Nada a acorda no mesmo processo. Hoje um vigia percebe e sobe o programa de novo. O limite saiu de medir os pregões anteriores: viva, ela nunca ficou calada mais de 8,5 segundos.

### O soluço a cada cinco minutos

Um sinal refazia uns 50 indicadores a cada vela, na mesma linha de execução que decide. Parava tudo por **1 segundo**. Tínhamos culpado o mercado.

### O outro soluço de cinco minutos

As leituras lentas do livro passaram de 2 a 5 por dia para **79**. Não era o motor: eram seis janelas de um editor de código abertas na mesma máquina.

### A área de trabalho remota

Uma reconexão coincidiu, no mesmo segundo, com 23 negócios descartados. A causa não ficou provada.

### O “0 ms” que era mentira

O painel dizia que a corretora executava em 0 milésimo. O relógio dela estava atrasado, e a hora vinha de antes do envio. Medido direito, uns **70 milésimos eram nossos**.

## Cinquenta contratos em um segundo

Receber rápido é metade. No simulador, mandamos comprar 50 contratos de índice em cerca de 1 segundo e 10 de dólar em 4, e depois vender tudo. Nenhuma ordem falhou. Mesmo assim, três coisas apareceram:

1. **A proteção ficou maior que a posição.** Por 0,6 segundo, havia um stop de 49 contratos para uma posição de 1. Se disparasse, viraria a conta ao contrário.
2. **A trava de perda disparou à toa.** Ela somava um resultado congelado com outro ao vivo.
3. **A saída demorou 3 segundos** entre o cancelamento e a ordem.

Hoje, a proteção nunca é maior que a posição, e quem diz o fim de uma ordem é a corretora. Silêncio não conta como resposta.

## Por que recomeçar do zero

O Python remendado aguentava a abertura. Mas em 78 pregões ele descartou negócios velhos em 2.430 rajadas. Na pior das últimas, com 2.961 negócios num segundo, uma ordem esperou 112 milésimos, quase todos parada na nossa fila.

O RTrader foi escrito inteiro em Rust. Cada parte tem a sua linha de execução, e quem decide não espera disco, tela nem corretora. Do gatilho à ordem entregue, metade das ordens sai em até:

```
Python  ████████████████████████████████████████  4,3 ms
Rust    ███▋                                      0,39 ms
```

A pior caiu de 112 para 3,8 milésimos.

São 189 ordens de um e 206 do outro, em dias e tipos de ordem diferentes. É uma referência, não uma corrida.

## O motor novo também errou

Rápido não quer dizer certo. Os três primeiros casos foram achados antes de causar estrago. Os outros aconteceram com o motor no ar.

### O stop que o motor não reconhecia

```rust
// errado: grava 0 ou 1 e compara com +1 ou -1
"lado" => p.lado as i64
// depois de uma queda:
n("lado") == f.lado as f64   // nunca dá igual

// certo: grava o que vai ler
"lado" => p.lado.sinal()
```

Se o programa caísse com posição aberta, trataria o próprio stop como ordem de outra pessoa. Nenhum teste gravava, derrubava e subia de novo.

### O prazo igual à demora

Duas saídas que se cruzam contavam como uma só se chegassem em até 300 milésimos. Mas o nosso próprio código segurava o aviso por esses mesmos 300. Passou em 15 mil dias simulados, porque a corretora de mentira respondia em 4. Agora o prazo parte da espera:

```rust
const CRUZA: Ns = DE_FORA + 350 * MS;
```

### A ordem esquecida na gaveta

Um pedido feito com o motor desligado ficava na pasta e iria ao mercado na subida seguinte, horas ou dias depois. Hoje, pedido com mais de 60 segundos só recebe a resposta “não feito”.

### O ganho que cancelava a si mesmo

Com o preço no alvo, o motor cancelava a própria ordem de ganho, que já estava na bolsa, e saía a mercado. O teste não via: a corretora de mentira executava a ordem no mesmo instante em que o motor lia o preço.

### O contrato que secou

```rust
// errado: o dólar fica no contrato que vence
let troca = vence == hoje && a != Ativo::Wdo;

// certo: vai para o seguinte, se houver
let troca = vence == hoje && (a != Ativo::Wdo || v.len() > 1);
```

No vencimento de dezembro, o motor avisou 1.782 vezes que a cotação do dólar tinha parado. Nossa explicação na hora foi “o contrato vence hoje e secou”. Era verdade, e o mercado já estava no contrato seguinte, com dez vezes mais negócios. Havia até um teste cobrando a regra errada.

### Os três segundos que não vieram

Em dois dias seguidos, o servidor deixou de mandar uns 3 segundos de ofertas, sem avisar. O livro gravado ficou torto por 45 e por 87 minutos. O motor agora percebe porque os preços saem de ordem, e pede o livro inteiro de novo.

## O mais difícil foi descobrir que a prova mentia

- **A prova que aprovava tudo.** Plantamos defeitos no código para ver se os testes percebiam. Todos foram “percebidos”, porque um teste já falhava sem defeito nenhum.
- **O programa trocado.** Três versões compiladas na mesma pasta: a terceira “passou” rodando o programa da segunda.
- **A corretora boazinha.** O simulador nunca recusava duas vezes seguidas. Com todas as recusas, apareceram 1.000 pedidos em 200 milésimos.
- **A lista marcada em bloco.** 101 funções foram dadas como testadas. Dezesseis não tinham teste.
- **O teste preso à palavra.** Um deles procurava o texto `DISCORDA` no código. A proteção tinha deixado de funcionar, e ele seguia passando.
- **A melhora que piorou.** Numa versão, o tempo da metade das ordens caiu 11,5%, e o do pior 1% subiu 25,5%.

Hoje, nenhuma versão entra no ar sem passar por quatro provas:

| | |
|---:|---|
| **291** | testes no programa que opera |
| **202** | defeitos plantados, um por vez, e todos percebidos |
| **113** | pregões reais tocados de novo |
| **5.000** | dias inventados por cenário, com queda, atraso e recusa |

## O programa virou 1% do caminho

Do negócio na bolsa à nossa ordem na bolsa, num momento comum do pregão, metade das vezes em até:

```
o dado chega      ████████████████████████████████████████  25,6 ms
o RTrader decide  ▌                                         0,34 ms
a ordem vai       ██████▎                                   4 ms
```

O RTrader leva **0,34 milésimo** para decidir e entregar a ordem. O caminho inteiro leva até **37,4 milésimos** na metade das vezes. As partes não somam o total, porque cada uma tem as suas demoras.

### Nas rajadas

| Dia | Negócios no segundo mais cheio | Pior espera do dia na fila |
|---|---:|---:|
| 22/12 | 13.424 | 28,5 ms |
| 29/12 | 7.114 | 10,0 ms |
| 30/12 | 6.097 | 11,5 ms |

Acelerar mais o código quase não muda nada. O que falta é distância, rede e um processador só nosso.

## O encaixe está pronto para o seu sinal

O RTrader vem sem estratégia nenhuma. Você escreve só a parte que diz “compre” ou “venda”. As travas, o stop, o alvo, a saída e a zeragem são do motor. Um sinal é um arquivo e uma linha:

```rust
impl Calculo for Rompimento {
    fn negocio(&mut self, n: &Negocio, dia: &Dia, out: &mut Vec<Sinal>) {
        let Some((max, min)) = self.faixa else { return };   // a primeira meia hora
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

É um trecho do exemplo, que mostra o encaixe, não como ganhar dinheiro. O código inteiro, com o teste e a comparação com o seu estudo, está em [Sinais](SINAIS.md). Para rodar, comece por [Instalar e rodar](INSTALAR.md), sempre no simulador.

## O que ainda não está provado

- A troca do dólar no vencimento só será vista ao vivo no fim de janeiro de 2027.
- Pedir o livro inteiro com ele cheio ainda não aconteceu num pregão.
- As pausas de 10 a 34 milésimos têm um suspeito, o processador dividido da nuvem. Não há prova.
- Nas rajadas mais fortes, o dado ainda chega atrasado. Com mais de meio segundo, o motor não abre posição.
- **Ser rápido não é ter vantagem.** O RTrader executa ordens. Ele não promete resultado, e a maioria das estratégias que estudamos não passou nos nossos próprios critérios.

### Se você só guardar cinco coisas

1. **Fila vazia não prova nada.** O atraso pode estar antes do seu relógio.
2. **Leia o log de quem você está culpando.** O nosso erro estava escrito no da DLL.
3. **Desconfie da prova que passa de primeira.** Quebre o código de propósito e veja se ela percebe.
4. **Olhe o pior caso, com a hora.** A média esconde a rajada.
5. **Escute quem opera.** Pelo menos quatro vezes o diagnóstico técnico estava errado, e quem olhava a tela estava certo.

---

**RTrader** é de autoria e propriedade da BYTETECH LTDA. Uso não comercial, nos termos da [licença](../LICENSE.md). Sugestões são bem-vindas em [Contribuir](../CONTRIBUTING.md), e só entram com a aprovação do dono.

ProfitDLL e Nelogica são nomes de seus donos. Este documento relata o nosso uso, não representa a empresa nem é aprovado por ela. A ProfitDLL não é fornecida com o RTrader e exige licença própria. Não houve engenharia reversa.

Este programa manda ordens de verdade. Operar na bolsa tem risco de perda, inclusive maior que o capital depositado. Nada aqui é recomendação de investimento.
