# Instalar e rodar

## O que é preciso

- Windows de 64 bits.
- Rust 1.99, da família `gnu`.
- Para operar: a **ProfitDLL** e a chave dela, contratadas com a Nelogica, e uma conta numa corretora que a aceite. Nada disso vem aqui. **Para compilar e testar, não precisa.**
- Python, só para as duas ferramentas da pasta `ferramentas`.

## 1. Compilar e testar

```
rustup toolchain install 1.99.0-x86_64-pc-windows-gnu
rustup override set 1.99.0-x86_64-pc-windows-gnu
cargo test --release
cargo build --release
```

Se algum teste falhar, **pare aí**: não ligue o motor a uma conta.

```
mkdir bin
copy target\release\rtrader.exe bin\
```

## 2. A pasta de trabalho

Crie uma pasta fora do repositório, por exemplo `C:\minha\pasta`, com um `estacoes.json`:

```json
{
  "formato": 1,
  "proximo": 2,
  "estacoes": {
    "1": {
      "nome": "Minha estação",
      "maquina": "MEU-COMPUTADOR",
      "papel": "motor",
      "publica_git": true,
      "publica_base": true,
      "news_bias": false,
      "contas": {
        "real": ["1001", 90002],
        "simulador": ["2001", 90001],
        "swing": ["1002", 90002]
      }
    }
  },
  "padrao": {
    "rtrader": {
      "versao": "1.3.3",
      "sha256": "0000000000000000000000000000000000000000000000000000000000000000"
    },
    "permanentes": {}
  }
}
```

- `maquina` é o nome do computador, em maiúsculas (`echo %COMPUTERNAME%`).
- Cada conta é `["número da conta", código da corretora]`. As três são exigidas. Se você não usa uma, repita a do simulador nela.
- `publica_git`, `publica_base`, `news_bias` e `padrao` servem a quem tem várias máquinas. Com uma só, deixe como está.

## 3. As credenciais

Só em variáveis de ambiente da sua máquina. **Nunca num arquivo deste repositório, nem numa issue.**

| variável | o que é |
|---|---|
| `PROFIT_DLL_PATH` | o caminho da ProfitDLL de 64 bits |
| `PROFIT_KEY` | a chave de ativação da DLL |
| `PROFIT_USER`, `PROFIT_PASS` | o usuário e a senha da DLL |
| `PROFIT_SENHA_ROTEAMENTO` | a senha de envio de ordens |
| `ESTACAO_CREDENCIAIS` | `estacao1`: diz de qual estação são estas credenciais |

O log da própria DLL pode conter a chave de ativação. Não o publique.

## 4. A primeira vez: só olhar

```
subir.bat C:\minha\pasta simulador --so-olhar --minutos 5
```

O motor entra na DLL, lê a conta e recebe o mercado, **sem mandar ordem nenhuma** e sem atender comandos. No console devem aparecer `RTRADER`, `COTACAO conectada`, `POSICAO_NA_SUBIDA` e `ASSINADOS`.

## 5. No simulador

```
subir.bat C:\minha\pasta simulador
```

- Sem `--so-olhar`, o motor manda na subida uma ordem de compra a R$ 0,01 em cada ativo, para a corretora recusar: é o `AQUECIMENTO_ROTEAMENTO`, que deixa o caminho pronto para a primeira ordem de verdade.
- Mande os primeiros [comandos](COMANDOS.md). Comece por `checar_limites`.
- Fique dias no simulador. Teste o que assusta: feche o programa com posição aberta e suba de novo, desligue a internet, feche a posição pelo celular.

## 6. Na conta real

`subir.bat C:\minha\pasta real`. Antes disso:

- ponha os **seus** limites, com `permanente` ([Proteções e limites](PROTECOES.md));
- comece com 1 contrato;
- tenha outro meio de zerar a posição, como o aplicativo da corretora;
- saiba que só pode haver **um** motor por licença da DLL.

## Se não subir

| mensagem | o que fazer |
|---|---|
| `falta a variavel ...` | defina a variável e abra outro terminal |
| `a maquina ... nao esta' na lista de estacoes` | confira `maquina` no `estacoes.json` |
| `as credenciais sao de outra estacao` | `ESTACAO_CREDENCIAIS` tem de ser `estacao1` |
| `a licenca da DLL nao esta' ativa` | confira `PROFIT_KEY` com a Nelogica |
| `ja' ha' um RTrader no ar` | feche o outro |
