# Perguntas

**Ele ganha dinheiro sozinho?**
Não. Sem um sinal, o RTrader só executa e protege o que o operador pede. Nenhum sinal vem incluído, e não há promessa de resultado.

**Posso usar na minha conta?**
Para uso pessoal, sem fim comercial, a [licença](../LICENSE.md) permite, por sua conta e risco. Comece no simulador. O texto que vale é o da licença, em inglês.

**Posso vender, ou cobrar para instalar?**
Não, sem uma licença da BYTETECH LTDA.

**É código aberto?**
O código é público e pode ser lido, testado e mudado, mas a licença proíbe o uso comercial. Por isso não é "código aberto" no sentido estrito.

**Se eu mandar uma melhoria, ela entra?**
Só com a aprovação do dono do projeto, e depois de passar por todos os testes. Veja [CONTRIBUTING.md](../CONTRIBUTING.md).

**Funciona no Linux ou no Mac?**
Não. O RTrader é só para Windows.

**Funciona com qualquer corretora?**
Com as que aceitam a ProfitDLL. Confirme com a sua e com a Nelogica.

**Preciso pagar a ProfitDLL?**
Isso é entre você e a Nelogica. Ela não vem aqui, e este projeto não tem ligação com ela.

**Vocês fizeram engenharia reversa da ProfitDLL?**
Não. O RTrader chama 30 funções dela, todas descritas no manual da Nelogica. O que contamos além disso foi visto de fora, usando a DLL: os valores que ela entrega, a demora das respostas e o log que ela grava. A DLL não foi descompilada nem alterada, e não é fornecida aqui.

**Dá para operar ações, opções ou outro futuro?**
Não. Só WIN, WDO e BIT. De outros contratos ele pode, no máximo, gravar o livro.

**Se o programa cair com a posição aberta?**
O stop e o alvo que já estavam na corretora continuam lá. O `subir.bat` sobe de novo, e o motor reconhece a posição. Trailing, piso e zeragem só funcionam com ele no ar.

**Posso deixar sozinho?**
Não é recomendado. Tenha sempre outro meio de zerar a posição.

**Por que os nomes e as mensagens são em português?**
Porque quem opera é brasileiro, e a mensagem tem de ser entendida na hora do aperto.

**Achei uma falha que pode causar perda ou expor uma conta.**
Não abra uma issue pública. Veja [SECURITY.md](../SECURITY.md).
