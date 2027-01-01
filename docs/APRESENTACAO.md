# Apresentação

O **RTrader** é um motor de operação para três contratos futuros da B3: o mini-índice (**WIN**), o mini-dólar (**WDO**) e o Bitcoin futuro (**BIT**). Ele roda no Windows, conversa com a corretora pela ProfitDLL da Nelogica e é escrito inteiro em Rust, sem nenhuma biblioteca de terceiros.

Autoria e propriedade da **BYTETECH LTDA**.

## O problema que ele resolve

Mandar uma ordem é fácil. Difícil é o que vem depois: a ordem que executou pela metade, a recusa que chegou tarde, o stop que a corretora não aceitou, a conexão que caiu com a posição aberta, a DLL que parou de responder. É nesses momentos que se perde dinheiro sem querer.

O RTrader foi escrito a partir desses casos. A regra que organiza tudo é: **a posição só muda quando a corretora confirma**, e na dúvida nada novo abre.

## O que ele faz

- **Executa** ordens a mercado e limitadas, com hora de entrada e de saída, e rajadas de ordens.
- **Protege** cada posição com stop e alvo que ficam **na corretora**, com trailing e piso de ganho. Se o programa cair, o stop e o alvo continuam lá.
- **Limita** a perda do dia, a meta, os contratos, a margem e as ordens por minuto, e zera no horário.
- **Se recupera**: ao subir no meio do pregão, reconhece a posição e as ordens que deixou.
- **Vigia** a DLL e a conexão, e avisa ou sobe de novo quando elas travam.
- **Registra** tudo: cada ordem, cada decisão, cada atraso.
- **Grava** o livro de ofertas, por preço e ordem a ordem, para estudo.
- **Aceita sinais**: há um encaixe pronto para uma estratégia automática. Nenhuma vem incluída.

## O que ele não faz

- **Não diz quando comprar ou vender.** Sem um sinal seu, ele só obedece ao operador.
- **Não garante lucro nem impede perda.** Um stop a mercado sai no preço que houver.
- **Não opera ações, opções nem outros futuros.**
- **Não funciona sem a ProfitDLL**, que é da Nelogica e exige licença própria.
- **Não tem tela.** Mostra o andamento no console e em arquivos. Os comandos também entram por arquivo, e qualquer programa pode escrever nele.

## Em números

| | |
|---|---|
| código e testes | cerca de 18 mil linhas de Rust |
| bibliotecas de terceiros | nenhuma |
| testes automáticos | cerca de 300, sem DLL, conta ou internet |
| erros plantados de propósito | 195, um por vez, todos percebidos na versão 1.3.3 |
| pregões gravados tocados a cada versão | 113, com o resultado comparado ao da versão anterior |
| tempo de decisão | cerca de 50 ns por negócio (uma máquina virtual de 4 núcleos, tocando um pregão gravado) |

O tempo de decisão é só o do programa. O caminho até a bolsa passa pela DLL, pela internet e pela corretora, e leva milhares de vezes mais. Os pregões gravados não fazem parte deste repositório.

## Um exemplo, do começo ao fim

1. O operador pede: comprar 1 WIN a mercado, com stop de 200 pontos e alvo de 300.
2. O motor confere 15 travas: a conta, o leilão, o horário, a margem, os contratos, o ritmo das ordens e outras.
3. A ordem sai. A posição **ainda é zero** para o motor.
4. A corretora confirma a execução. Agora a posição é 1, e o stop e o alvo vão para a corretora.
5. O preço chega ao alvo. A corretora executa, e o motor cancela o stop que sobrou.
6. O motor confere: posição zero, nenhuma ordem viva. O resultado entra na conta do dia.

Se algo sair do roteiro (parte da ordem executou, o stop foi recusado, a conexão caiu no passo 4), há uma regra escrita e um teste para o caso. Elas estão em [Proteções e limites](PROTECOES.md).

## Para quem é

- Quem estuda sistemas de negociação e quer ver um inteiro, com os casos ruins tratados.
- Quem usa a ProfitDLL e quer uma referência em Rust.
- Quem quer sugerir melhorias: veja [como contribuir](../CONTRIBUTING.md).

O uso é **não comercial** ([licença](../LICENSE.md)). Para outro uso, fale com a BYTETECH LTDA.

## Risco

Este programa manda ordens de verdade. Um erro dele, da DLL, da rede ou de quem o opera pode causar perda, inclusive maior que o capital depositado. Ele vem sem garantia nenhuma e não é recomendação de investimento.
