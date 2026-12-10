@echo off
setlocal
set "MIDOT_EXE=C:\Users\Public\Project\Release\MiDot\.received\windows-x64\20261112T192040440211Z-4148ffa6c0d24c64\MiDot.exe"
set "PROJ_DIR=%~dp0"
if "%PROJ_DIR:~-1%"=="\" set "PROJ_DIR=%PROJ_DIR:~0,-1%"

"%MIDOT_EXE%" --headless --path "%PROJ_DIR%" -s res://tests/run_voice_mode_e2e.gd %*
exit /b %ERRORLEVEL%
