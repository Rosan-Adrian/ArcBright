@echo off
rem Builds bin\ArcBright.exe: cargo build, then the icon, manifest and version info are stamped in.
setlocal
cd /d "%~dp0"
set CARGO=cargo
where cargo >nul 2>nul || set CARGO=%USERPROFILE%\.cargo\bin\cargo.exe
"%CARGO%" build --release || exit /b 1
if not exist bin mkdir bin
copy /y target\release\arcbright.exe bin\ArcBright.exe >nul || exit /b 1
rem The version comes from Cargo.toml.
target\release\stamp.exe bin\ArcBright.exe assets\icon.ico assets\app.manifest || exit /b 1
for %%F in (bin\ArcBright.exe) do echo bin\ArcBright.exe  %%~zF bytes
