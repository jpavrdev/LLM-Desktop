# Abre o aplicativo compilado, espera a janela aparecer e salva uma captura dela.
# Serve para conferir, depois de uma mudança, que o programa inicia e desenha.
#
# Uso: powershell -File scripts\smoke-test.ps1 [-Captura caminho.png] [-Perfil debug|release]
#      [-Argumentos '--open id'] [-PidExistente pid] [-Esperar segundos]
#
# Com -PidExistente, não abre nada: só captura a janela de um programa já aberto.
param(
    [string]$Captura = (Join-Path $env:TEMP 'glm-desktop-captura.png'),
    [string]$Perfil = 'debug',
    [string]$Argumentos = '',
    [int]$Segundos = 20,
    [int]$PidExistente = 0,
    [int]$Esperar = 5
)

$ErrorActionPreference = 'Stop'

Add-Type -AssemblyName System.Drawing
Add-Type @'
using System;
using System.Runtime.InteropServices;
public static class Janela {
    [DllImport("user32.dll")] public static extern bool PrintWindow(IntPtr hwnd, IntPtr hdc, uint flags);
    [DllImport("user32.dll")] public static extern bool GetWindowRect(IntPtr hwnd, out RECT rect);
    [DllImport("user32.dll")] public static extern bool SetProcessDPIAware();
    [StructLayout(LayoutKind.Sequential)] public struct RECT { public int Left; public int Top; public int Right; public int Bottom; }
}
'@
[void][Janela]::SetProcessDPIAware()

if ($PidExistente -gt 0) {
    $proc = Get-Process -Id $PidExistente
    $proc.Refresh()
    if ($proc.HasExited -or $proc.MainWindowHandle -eq [IntPtr]::Zero) {
        throw "O processo $PidExistente não tem mais janela."
    }
} else {
    # O cargo sabe onde fica a pasta de compilação, que muda com CARGO_TARGET_DIR ou
    # com um .cargo/config.toml. Sem o cargo no PATH, usa a pasta padrão do projeto.
    $base = Join-Path (Split-Path -Parent $PSScriptRoot) 'target'
    $cargo = $null
    try { $cargo = Get-Command cargo -ErrorAction Stop } catch { }
    if ($cargo) {
        try {
            $json = & $cargo.Source metadata --format-version 1 --no-deps
            $meta = $json | ConvertFrom-Json
            if ($meta.target_directory) { $base = $meta.target_directory }
        } catch {
            # Fica com a pasta padrão.
        }
    }
    $exe = Join-Path $base "$Perfil\glm-desktop.exe"
    if (-not (Test-Path $exe)) {
        throw "Executável não encontrado: $exe. Rode 'cargo build' antes."
    }

    # Atenção aos nomes: variáveis no PowerShell não diferenciam maiúsculas, então
    # esta não pode se chamar `$argumentos` (seria o mesmo que o parâmetro `$Argumentos`).
    $argumentosDoApp = @()
    if (-not [string]::IsNullOrWhiteSpace($Argumentos)) {
        $argumentosDoApp = @($Argumentos.Split(' ', [System.StringSplitOptions]::RemoveEmptyEntries))
    }
    # Sem argumentos, o Start-Process não aceita uma lista vazia.
    $inicio = @{ FilePath = $exe; PassThru = $true; RedirectStandardError = (Join-Path $env:TEMP 'glm-desktop-erro.log') }
    if ($argumentosDoApp.Count -gt 0) {
        $inicio.ArgumentList = $argumentosDoApp
    }
    $proc = Start-Process @inicio

    $limite = (Get-Date).AddSeconds($Segundos)
    $pronto = $false
    while ((Get-Date) -lt $limite) {
        $proc.Refresh()
        if ($proc.HasExited) {
            throw "O aplicativo fechou sozinho (código $($proc.ExitCode)). Veja o log: $env:TEMP\glm-desktop-erro.log"
        }
        if ($proc.MainWindowHandle -ne [IntPtr]::Zero) {
            $pronto = $true
            break
        }
        Start-Sleep -Milliseconds 200
    }
    if (-not $pronto) {
        Stop-Process -Id $proc.Id -Force -ErrorAction SilentlyContinue
        throw "A janela não apareceu em $Segundos segundos."
    }
}

# Tempo para os quadros serem desenhados.
Start-Sleep -Seconds $Esperar
$proc.Refresh()
if ($proc.HasExited) {
    throw "O aplicativo fechou (código $($proc.ExitCode)). Veja o log: $env:TEMP\glm-desktop-erro.log"
}

$hwnd = $proc.MainWindowHandle
$rect = New-Object Janela+RECT
[void][Janela]::GetWindowRect($hwnd, [ref]$rect)
$largura = $rect.Right - $rect.Left
$altura = $rect.Bottom - $rect.Top
$bmp = New-Object System.Drawing.Bitmap $largura, $altura
$g = [System.Drawing.Graphics]::FromImage($bmp)
$hdc = $g.GetHdc()
$capturou = [Janela]::PrintWindow($hwnd, $hdc, 2)
$g.ReleaseHdc($hdc)
$g.Dispose()
$bmp.Save($Captura, [System.Drawing.Imaging.ImageFormat]::Png)
$bmp.Dispose()

"pid: $($proc.Id) | janela: ${largura}x${altura} | captura: $capturou | arquivo: $Captura"
$log = Join-Path $env:TEMP 'glm-desktop-erro.log'
if ((Test-Path $log) -and (Get-Item $log).Length -gt 0) {
    '--- saída de erro do aplicativo ---'
    Get-Content $log
}
