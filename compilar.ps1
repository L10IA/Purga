# Compila Purga, le mete el icono y deja Purga.exe en esta carpeta. Necesita Rust (rustup; vale la toolchain MSVC o la GNU).
$ErrorActionPreference = 'Stop'
$env:PATH = "$HOME\.cargo\bin;$env:PATH"
Set-Location $PSScriptRoot
cargo test --workspace; if ($LASTEXITCODE) { throw 'Fallan las pruebas.' }
cargo build --release --bins; if ($LASTEXITCODE) { throw 'No compila.' }
$sal = (cargo metadata --format-version 1 --no-deps | ConvertFrom-Json).target_directory + '\release'
& "$sal\empaquetar.exe" "$sal\Purga.exe" "$PSScriptRoot\assets\purga.ico" 'Purga: sistema y tokens' '3.0'; if ($LASTEXITCODE) { throw 'No se pudo poner el icono.' }
Copy-Item "$sal\Purga.exe" "$PSScriptRoot\Purga.exe" -Force   # cierra Purga antes
Copy-Item "$sal\purga-linea.exe" "$PSScriptRoot\purga-linea.exe" -Force   # barra de estado de Claude Code
