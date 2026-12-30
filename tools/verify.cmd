@echo off
setlocal
pushd "%~dp0" || exit /b 1
if not defined CARGO_TARGET_DIR set "CARGO_TARGET_DIR=%CD%\target"
echo OFFLINE ONLY: simulation success does not establish flash readiness.
if exist "%CD%\local\rom-hashes.cmd" call "%CD%\local\rom-hashes.cmd" || goto failed
if not "%~1"=="" (
    set "RX_CAPTURE=%~f1"
    if not defined RX_SHA256 (echo Set RX_SHA256 in tools\local\rom-hashes.cmd before supplying a receiver capture. & goto failed)
    powershell.exe -NoProfile -NonInteractive -Command "$ErrorActionPreference='Stop'; $sha=[Security.Cryptography.SHA256]::Create(); if ([BitConverter]::ToString($sha.ComputeHash([IO.File]::ReadAllBytes($env:RX_CAPTURE))).Replace('-','') -ne $env:RX_SHA256.ToUpperInvariant()) {throw 'Receiver capture does not match the supplied revision'}" || goto failed
)
if not "%~2"=="" (
    set "TX_CAPTURE=%~f2"
    if not defined TX_SHA256 (echo Set TX_SHA256 in tools\local\rom-hashes.cmd before supplying a remote capture. & goto failed)
    powershell.exe -NoProfile -NonInteractive -Command "$ErrorActionPreference='Stop'; $sha=[Security.Cryptography.SHA256]::Create(); if ([BitConverter]::ToString($sha.ComputeHash([IO.File]::ReadAllBytes($env:TX_CAPTURE))).Replace('-','') -ne $env:TX_SHA256.ToUpperInvariant()) {throw 'Remote capture does not match the supplied revision'}" || goto failed
)
where cl.exe >nul 2>&1 || (echo Run from a Visual Studio Developer Command Prompt. & goto failed)
cargo test --offline --locked || goto failed
cargo build --offline --release --locked || goto failed
set "TOOLS=%CARGO_TARGET_DIR%\release\mc003s-tools.exe"
"%TOOLS%" ui-time-check || goto failed
set "OUT=%CARGO_TARGET_DIR%\offline"
if not exist "%OUT%" mkdir "%OUT%" || goto failed
cl /nologo /W4 /WX /std:c11 /TC /Fo"%OUT%\\" /Fe:"%OUT%\checks.exe" model\lamp.c model\test_lamp.c || goto failed
"%OUT%\checks.exe" || goto failed
cl /nologo /W4 /WX /std:c11 /TC /Fo"%OUT%\\" /Fe:"%OUT%\trace.exe" model\lamp.c model\trace.c || goto failed
"%OUT%\trace.exe" > "%OUT%\events.txt" || goto failed
if exist "%OUT%\gestures.w14" del /q "%OUT%\gestures.w14" || goto failed
"%TOOLS%" asm gestures.asm "%OUT%\gestures.w14" || goto failed
"%TOOLS%" inspect "%OUT%\gestures.w14" || goto failed
"%TOOLS%" check "%OUT%\gestures.w14" < "%OUT%\events.txt" || goto failed
if "%~1"=="" goto complete
"%TOOLS%" stock-check "%~1" "%OUT%\gestures.w14" || goto failed
"%TOOLS%" linked-check "%~1" || goto failed
"%TOOLS%" timing-check "%~1" || goto failed
set "LINKED=%CARGO_TARGET_DIR%\linked-NON-FLASHABLE.bin"
if exist "%LINKED%" del /q "%LINKED%" || goto failed
"%TOOLS%" link "%~1" "%LINKED%" || goto failed
if "%~2"=="" goto complete
"%TOOLS%" pair-check "%~2" "%~1" "%OUT%\gestures.w14" || goto failed
:complete
echo Completed offline checks. NOT FOR FLASHING.
popd
exit /b 0
:failed
popd
exit /b 1
