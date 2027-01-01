@echo off
REM RTrader - sobe o motor.
REM   subir.bat PASTA_DE_TRABALHO simulador|real|swing [--so-olhar] [--minutos N] [--anterior AAAAMMDD]
REM Codigos do motor: 0 fim, 75 subir de novo, 76 outra conta (conta_proxima.txt), 1 nao pode subir, 2 chamado errado.
REM Outro codigo = o programa caiu: sobe de novo. O -1073741510 e' o Ctrl+C do operador: fica fechado.
setlocal EnableDelayedExpansion
title RTrader
set "RT=%~dp0"
set "RT_PASTA=%~1"
set "CONTA=%~2"
if "%CONTA%"=="" (
    echo  uso: subir.bat PASTA_DE_TRABALHO simulador^|real^|swing [--so-olhar] [--minutos N] [--anterior AAAAMMDD]
    exit /b 2
)
if not exist "%RT_PASTA%\estacoes.json" (
    echo  falta o estacoes.json em %RT_PASTA%
    exit /b 1
)
for %%v in (PROFIT_DLL_PATH PROFIT_KEY PROFIT_USER PROFIT_PASS PROFIT_SENHA_ROTEAMENTO ESTACAO_CREDENCIAIS) do if not defined %%v (
    echo  falta a variavel %%v
    exit /b 1
)
set "PROXIMA=%RT_PASTA%\conta_proxima.txt"
set /a VEZES=0
set /a QUEDAS=0
del "%PROXIMA%" >nul 2>&1
:SOBE
REM quantas vezes o programa ja' caiu nesta subida: depois de duas, ele segue sem o livro ordem a ordem
set "RT_QUEDAS=!QUEDAS!"
"%RT%bin\rtrader.exe" motor --conta %CONTA% --pasta "%RT_PASTA%" --dados "%RT%dados" %3 %4 %5 %6 %7
set "RC=!errorlevel!"
echo  RTrader terminou com o codigo !RC!
set "NOVA="
if exist "%PROXIMA%" set /p NOVA=<"%PROXIMA%"
del "%PROXIMA%" >nul 2>&1
if defined NOVA set "CONTA=!NOVA!"
set "CAIU=1"
for %%c in (0 1 2 76 -1073741510) do if "!RC!"=="%%c" set "CAIU="
if defined CAIU (
    set /a VEZES+=1
    REM 77 = subiu de novo por conta propria: o login que nao veio. Nada caiu
    if not "!RC!"=="77" set /a QUEDAS+=1
    if !VEZES! LEQ 20 (
        ping -n 4 127.0.0.1 >nul
        goto SOBE
    )
)
if "!RC!"=="76" if defined NOVA (
    ping -n 4 127.0.0.1 >nul
    goto SOBE
)
exit /b !RC!
