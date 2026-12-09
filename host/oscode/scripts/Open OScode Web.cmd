@echo off
setlocal
set "PYTHONUTF8=1"
"%~dp0resources\host\oscode-host.exe" --browser --renderer "%~dp0resources\renderer" --guest-archive "%~dp0resources\guest\rcore-oscode-guest.tar" %*
if errorlevel 1 pause
