@echo off
cd /d "%~dp0"
schtasks /Run /TN FeishuWeb >nul 2>&1
if errorlevel 1 start "" /min python "%~dp0server.py" --no-open
timeout /t 1 >nul
start "" "http://127.0.0.1:8766/?g=g26"
