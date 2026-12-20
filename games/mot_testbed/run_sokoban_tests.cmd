@echo off
setlocal
set "MIDOT_EXE=C:\Users\Public\Project\Release\MiDot\.received\windows-x64\20261112T192040440211Z-4148ffa6c0d24c64\MiDot.exe"
set "PROJ_DIR=%~dp0"
set "PROJ_DIR=%PROJ_DIR:~0,-1%"
if "%MOT_ORIGIN_URL%"=="" set "MOT_ORIGIN_URL=http://127.0.0.1:19210"

if "%~1"=="--visual" (
    "%MIDOT_EXE%" --path "%PROJ_DIR%" --script "res://tests/run_sokoban_nl_regression.gd" -- %*
) else (
    "%MIDOT_EXE%" --headless --path "%PROJ_DIR%" --script "res://tests/run_sokoban_nl_regression.gd" -- %*
)
exit /b %ERRORLEVEL%
