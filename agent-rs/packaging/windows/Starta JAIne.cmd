@echo off
cd /d "%~dp0"
"bin\jaine-agent.exe" web
set status=%errorlevel%
if not "%status%"=="0" (
  echo.
  echo JAIne kunde inte starta ^(felkod %status%^). Se README.md, avsnittet Felsökning.
  pause
)
exit /b %status%
