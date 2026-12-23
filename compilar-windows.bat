@echo off
chcp 65001 >nul
setlocal
cd /d "%~dp0"
echo === Muse Browser: compilando para Windows ===
where cargo >nul 2>nul
if errorlevel 1 (
  echo Rust nao encontrado. Instale pelo https://rustup.rs e rode de novo.
  pause
  exit /b 1
)
cargo build --release -p muse-browser
if errorlevel 1 (
  echo.
  echo A compilacao falhou. Veja o erro acima.
  pause
  exit /b 1
)
copy /y "target\release\MuseBrowser.exe" "MuseBrowser.exe" >nul
echo.
echo Pronto: MuseBrowser.exe gerado nesta pasta.
pause
