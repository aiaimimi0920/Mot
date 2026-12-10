@echo off
setlocal
set "MIDOT_EXE=C:\Users\Public\Project\Release\MiDot\.received\windows-x64\20261112T192040440211Z-4148ffa6c0d24c64\MiDot.exe"
set "PROJ_DIR=%~dp0"
set "PROJ_DIR=%PROJ_DIR:~0,-1%"
start "" "%MIDOT_EXE%" -e --path "%PROJ_DIR%"
