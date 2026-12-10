@echo off
setlocal
set "MIDOT_EXE=C:\Users\Public\Project\Release\MiDot\.received\windows-x64\20261112T192040440211Z-4148ffa6c0d24c64\MiDot.exe"
set "PROJ_DIR=%~dp0"
if "%PROJ_DIR:~-1%"=="\" set "PROJ_DIR=%PROJ_DIR:~0,-1%"

if not exist "%MIDOT_EXE%" (
    echo [ERROR] MiDot engine binary not found at: "%MIDOT_EXE%"
    exit /b 1
)

set "HEADLESS_FLAG=--headless"
set "CASES_ARG="

:parse_args
if "%~1"=="" goto run_now
if /I "%~1"=="--visual" (
    set "HEADLESS_FLAG="
    shift
    goto parse_args
)
if /I "%~1"=="--headless" (
    set "HEADLESS_FLAG=--headless"
    shift
    goto parse_args
)
set "FIRST_CH=%~1"
if "%FIRST_CH:~0,2%"=="--" (
    set "CASES_ARG=%CASES_ARG% %~1"
) else (
    set "CASES_ARG=--cases=%~1"
)
shift
goto parse_args

:run_now
"%MIDOT_EXE%" %HEADLESS_FLAG% --path "%PROJ_DIR%" --script "res://tests/run_connect_four_nl_regression.gd" -- %CASES_ARG%
exit /b %ERRORLEVEL%
