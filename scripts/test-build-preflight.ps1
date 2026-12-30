# Naygo — regresión del empaquetado: no mezclar entregas viejas y nuevas, ni la versión normal con la
# interna.
# Copyright (c) 2026 Nicolás Groth <ngroth@gmail.com>. ISGroth.
# SPDX-License-Identifier: MIT
#
# Uso (Windows PowerShell 5.1):
#   powershell -ExecutionPolicy Bypass -File scripts\test-build-preflight.ps1
# Trabaja sobre una copia temporal, con un cargo simulado: no compila ni toca dist/. Del verdadero solo
# usa `cargo tree`.

$ErrorActionPreference = 'Stop'
if ($PSVersionTable.PSVersion.Major -gt 5) {
    throw 'Usa Windows PowerShell 5.1: con otra versión no se pueden crear los ejecutables de prueba.'
}
$repo = Split-Path -Parent $PSScriptRoot
$fixture = Join-Path ([System.IO.Path]::GetTempPath()) ("naygo-preflight-test-" + [guid]::NewGuid())
$fixtureDist = Join-Path $fixture 'dist'
$fixtureExe = Join-Path $fixture 'target\release\naygo.exe'
$buildScript = Join-Path $fixture 'scripts\build-release.ps1'
$savedPath = $env:PATH
# Los datos de firma de este equipo no participan.
$savedEnv = @{}
Get-ChildItem Env: | Where-Object { $_.Name -like 'NAYGO_*' -or $_.Name -like 'SIGNPATH_*' } |
    ForEach-Object { $savedEnv[$_.Name] = $_.Value }

function Clear-BuildEnvironment {
    Get-ChildItem Env: | Where-Object { $_.Name -like 'NAYGO_*' -or $_.Name -like 'SIGNPATH_*' } |
        ForEach-Object { Remove-Item -LiteralPath "Env:$($_.Name)" }
}

function Assert-True([bool]$condition, [string]$message) {
    if (-not $condition) { throw $message }
}

function Assert-Refused([scriptblock]$action, [string]$pattern, [string]$message) {
    try { & $action 3>$null 6>$null | Out-Null }
    catch {
        if ($_.Exception.Message -notmatch $pattern) { throw }
        return
    }
    throw $message
}

function Get-DistNames { @(Get-ChildItem -LiteralPath $fixtureDist | ForEach-Object Name | Sort-Object) -join ' ' }

try {
    Clear-BuildEnvironment

    # --- Lo que se publica no puede llevar el sistema de extensiones ---
    $release = [IO.File]::ReadAllLines((Join-Path $repo '.github\workflows\release.yml'))
    $active = @($release | Where-Object {
        $_ -notmatch '^\s*#' -and $_ -match 'extensions|InternalExtensions|NAYGO_INTERNAL_BUILD|--features|--all-features'
    })
    Assert-True ($active.Count -eq 0) "release.yml activa características que no se publican: $($active -join '; ')"
    # Lo que de verdad resuelve cargo sin pedirle nada: da lo mismo qué Cargo.toml lo active, o cómo esté escrito.
    $tree = @(cargo tree --manifest-path (Join-Path $repo 'Cargo.toml') -p naygo-ui-slint -e normal --prefix none --locked)
    Assert-True ($LASTEXITCODE -eq 0 -and $tree -match '^naygo-core ') 'No se pudo revisar qué se compila en la versión normal.'
    $engine = @($tree -match '^(wasmi|ed25519-compact) ')
    Assert-True ($engine.Count -eq 0) "La versión normal lleva extensiones: $($engine -join '; ')"

    # --- El instalador interno es otra aplicación ---
    $installer = [IO.File]::ReadAllText((Join-Path $repo 'installer\naygo.iss'))
    $guids = @([regex]::Matches($installer, '(?m)^\s*#define MyAppGuid "(.+)"') | ForEach-Object { $_.Groups[1].Value })
    Assert-True ($guids.Count -eq 2 -and $guids[0] -ne $guids[1]) 'El instalador interno necesita su propio AppId.'
    Assert-True ($guids[1] -eq '{{B7E6A4C2-1F3D-4E9B-9C2A-A1B2C3D4E5F6}}') 'Cambió el AppId de la versión normal.'
    $internal = $false; $normalOnly = $false
    foreach ($line in $installer -split "`r?`n") {
        if ($line -eq '#ifdef Internal') { $internal = $true }
        elseif ($line -eq '#ifndef Internal') { $normalOnly = $true }
        elseif ($line -eq '#else' -and $internal) { $internal = $false; $normalOnly = $true }
        elseif ($line -eq '#endif') { $internal = $false; $normalOnly = $false }
        elseif ($line -match '^Root: HKA') {
            Assert-True $normalOnly "La versión interna registraría algo de la normal: $line"
        }
    }

    # --- Copia de trabajo ---
    $folders = 'scripts', 'dist', 'installer', 'assets\icons', 'target\release' |
        ForEach-Object { Join-Path $fixture $_ }
    New-Item -ItemType Directory -Path $folders | Out-Null
    foreach ($file in 'scripts\build-release.ps1', 'scripts\NaygoSigning.psm1', 'installer\LEEME.txt',
        'assets\icons\logo_naygo.png', 'LICENSE', 'THIRD-PARTY-NOTICES.md') {
        Copy-Item -LiteralPath (Join-Path $repo $file) -Destination (Join-Path $fixture $file)
    }
    [IO.File]::WriteAllText((Join-Path $fixture 'Cargo.toml'), "[workspace.package]`nversion = `"0.5.4`"`n")
    # Dos ejecutables que solo se distinguen por el nombre del producto, como los de build.rs.
    $products = @{ normal = 'Naygo'; interna = 'Naygo (interna)' }
    foreach ($kind in $products.Keys) {
        Add-Type -OutputType ConsoleApplication -OutputAssembly (Join-Path $fixture "$kind.exe") -TypeDefinition @"
[assembly: System.Reflection.AssemblyProduct("$($products[$kind])")]
[assembly: System.Reflection.AssemblyInformationalVersion("0.5.4")]
public static class $($kind)Program { public static void Main() {} }
"@
    }
    function Set-Executable([string]$kind) {
        Copy-Item -LiteralPath (Join-Path $fixture "$kind.exe") -Destination $fixtureExe -Force
    }

    $env:PATH = ''
    function Test-Path {
        param([Parameter(Position = 0)][string]$Path, [string]$LiteralPath, [Alias('Type')][string]$PathType = 'Any')
        $candidate = if ($LiteralPath) { $LiteralPath } else { $Path }
        if ($candidate -match 'Inno Setup 6[\\/]ISCC\.exe$') { return $false }
        Microsoft.PowerShell.Management\Test-Path -LiteralPath $candidate -PathType $PathType
    }
    # Compila lo que le piden, y deja anotado cómo.
    $cargoCall = @{}
    function cargo {
        $cargoCall.Arguments = $args -join ' '
        $cargoCall.BuildId = $env:NAYGO_BUILD_ID
        $cargoCall.Internal = $env:NAYGO_INTERNAL_BUILD
        Set-Executable $(if ($args -contains 'extensions-dev') { 'interna' } else { 'normal' })
        $global:LASTEXITCODE = 0
    }

    # --- Un setup previo de la misma versión no se mezcla con un portable nuevo ---
    $oldSetup = Join-Path $fixtureDist 'Naygo-0.5.4-setup.exe'
    $oldZip = Join-Path $fixtureDist 'Naygo-0.5.4-portable.zip'
    $oldManifest = Join-Path $fixtureDist 'SHA256SUMS.txt'
    [IO.File]::WriteAllText($oldSetup, 'old setup')
    [IO.File]::WriteAllText($oldZip, 'old portable')
    [IO.File]::WriteAllText($oldManifest, 'old manifest')
    function Assert-OldDelivery([string]$message) {
        Assert-True ([IO.File]::ReadAllText($oldSetup) -eq 'old setup' -and
            [IO.File]::ReadAllText($oldZip) -eq 'old portable' -and
            [IO.File]::ReadAllText($oldManifest) -eq 'old manifest') $message
    }
    Assert-Refused { & $buildScript -SkipBuild } 'existe un setup previo' 'El preflight no rechazó un setup previo sin ISCC.'
    Assert-OldDelivery 'El preflight modificó la distribución anterior.'
    Write-Host 'Preflight: setup y portable previos preservados; mezcla rechazada.'

    # --- La versión interna nunca se firma ---
    Set-Executable 'interna'
    foreach ($parameter in 'SignToolPath', 'CertificateThumbprint', 'TimestampUrl') {
        $signing = @{ $parameter = 'dato de firma' }
        Assert-Refused { & $buildScript -SkipBuild -InternalExtensions @signing } 'no se firma' "Se aceptó -$parameter."
    }
    foreach ($name in 'NAYGO_SIGNTOOL', 'NAYGO_SIGN_CERT_SHA1', 'NAYGO_SIGN_TIMESTAMP_URL', 'SIGNPATH_API_TOKEN') {
        Set-Item -LiteralPath "Env:$name" -Value 'dato de firma'
        Assert-Refused { & $buildScript -SkipBuild -InternalExtensions } 'no se firma' "Se aceptó $name."
        Clear-BuildEnvironment
    }
    Assert-Refused { & $buildScript -ExecutableOnly -InternalExtensions } 'ExecutableOnly' 'Se aceptó -ExecutableOnly.'

    # --- Un ejecutable no se empaqueta como si fuera de la otra versión ---
    Remove-Item -LiteralPath $oldSetup
    $before = Get-DistNames
    Assert-Refused { & $buildScript -SkipBuild } 'ProductName' 'Se empaquetó como normal un ejecutable interno.'
    Set-Executable 'normal'
    Assert-Refused { & $buildScript -SkipBuild -InternalExtensions } 'ProductName' 'Se empaquetó como interno un ejecutable normal.'
    Assert-True ((Get-DistNames) -eq $before) 'Un ejecutable equivocado llegó a dist.'
    [IO.File]::WriteAllText($oldSetup, 'old setup')
    Write-Host 'Preflight: la interna no se firma ni se confunde con la normal.'

    # --- La interna se compila y se guarda aparte ---
    & $buildScript -InternalExtensions 3>$null 6>$null
    Assert-True ($cargoCall.Arguments -match '--features extensions-dev$' -and $cargoCall.Internal -eq '1') `
        "La versión interna se compiló así: $($cargoCall.Arguments)"
    Assert-True ($cargoCall.BuildId -match '^\d{12}$') 'La versión interna necesita su ID de build.'
    Assert-OldDelivery 'La versión interna modificó la normal.'
    Assert-True ((Get-DistNames) -eq 'Naygo-0.5.4-portable.zip Naygo-0.5.4-portable-interna.zip Naygo-0.5.4-setup.exe SHA256SUMS.txt SHA256SUMS-interna.txt') `
        "Nombres inesperados en dist: $(Get-DistNames)"
    Assert-True ([IO.File]::ReadAllText((Join-Path $fixtureDist 'SHA256SUMS-interna.txt')) -match '  Naygo-0\.5\.4-portable-interna\.zip\s*$') `
        'Los checksums internos no son del portable interno.'

    # --- La normal sigue igual, también después de una interna en la misma consola ---
    Remove-Item -LiteralPath $oldSetup
    & $buildScript 3>$null 6>$null
    Assert-True ($cargoCall.Arguments -eq 'build --release --locked --jobs 1 -p naygo-ui-slint' -and -not $cargoCall.Internal) `
        "La versión normal se compiló así: $($cargoCall.Arguments)"
    Assert-True ([IO.File]::ReadAllText($oldManifest) -match '  Naygo-0\.5\.4-portable\.zip\s*$') `
        'Los checksums normales no son del portable normal.'
    Write-Host 'Preflight: la normal y la interna se compilan y se nombran aparte.'
} finally {
    $env:PATH = $savedPath
    Clear-BuildEnvironment
    foreach ($name in $savedEnv.Keys) { Set-Item -LiteralPath "Env:$name" -Value $savedEnv[$name] }
    Remove-Item function:Test-Path -ErrorAction SilentlyContinue
    if (Microsoft.PowerShell.Management\Test-Path -LiteralPath $fixture) {
        $resolvedFixture = (Get-Item -LiteralPath $fixture).FullName
        $resolvedTemp = (Get-Item -LiteralPath ([IO.Path]::GetTempPath())).FullName.TrimEnd('\') + '\'
        if (-not $resolvedFixture.StartsWith($resolvedTemp, [StringComparison]::OrdinalIgnoreCase) -or
            -not ([IO.Path]::GetFileName($resolvedFixture).StartsWith('naygo-preflight-test-'))) {
            throw "No se limpió una ruta temporal inesperada: $resolvedFixture"
        }
        Remove-Item -LiteralPath $resolvedFixture -Recurse -Force
    }
}
