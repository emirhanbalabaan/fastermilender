@echo off
REM Starts the bridge and opens the studio page. Keep this window open while rendering.
cd /d "%~dp0"
start "" http://127.0.0.1:17420/
target\release\fastermilender.exe serve projects\studio
pause
