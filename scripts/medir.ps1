<#
.SYNOPSIS
  Mide RNF-01 a RNF-06 y RNF-10 de MBrightNess en Windows (nivel 4 del plan de pruebas).

.DESCRIPTION
  Arranca la app, espera 30 s, toma 120 muestras (RAM, CPU, handles) cada 5 s,
  hace 1000 cambios de brillo por la CLI, vuelve a medir handles y RAM, e
  imprime una tabla con cada RNF: valor medido, meta y si pasa. La tabla
  completa (y un JSON) se guarda en -Salida para pegarla en docs/PRUEBAS-HARDWARE.md.

.PARAMETER Exe
  Ruta al MBrightNess.exe release.
.PARAMETER Muestras
  Cantidad de muestras en reposo (por defecto 120).
.PARAMETER Intervalo
  Segundos entre muestras (por defecto 5).
.PARAMETER Espera
  Segundos de espera tras arrancar, antes de medir (por defecto 30).
.PARAMETER Cambios
  Cantidad de cambios de brillo por la CLI (por defecto 1000).
.PARAMETER Salida
  Carpeta donde se escriben resultados-medicion.txt y .json.

.EXAMPLE
  .\scripts\medir.ps1 -Exe .\target\release\MBrightNess.exe
#>
[CmdletBinding()]
param(
    [string]$Exe = ".\target\release\MBrightNess.exe",
    [int]$Muestras = 120,
    [int]$Intervalo = 5,
    [int]$Espera = 30,
    [int]$Cambios = 1000,
    [string]$Salida = ".\medicion"
)

$ErrorActionPreference = "Stop"

if (-not (Test-Path $Exe)) { throw "No existe $Exe (compila con cargo build --release)" }
$Exe = (Resolve-Path $Exe).Path
New-Item -ItemType Directory -Force -Path $Salida | Out-Null
$nombre = [System.IO.Path]::GetFileNameWithoutExtension($Exe)
$resultados = New-Object System.Collections.Generic.List[object]

function Agregar([string]$Id, [string]$Que, $Valor, [string]$Meta, [bool]$Pasa) {
    $resultados.Add([pscustomobject]@{
        RNF    = $Id
        Medida = $Que
        Valor  = $Valor
        Meta   = $Meta
        Pasa   = if ($Pasa) { "SI" } else { "NO" }
    })
}

function Redondear($x, [int]$d = 3) { [math]::Round([double]$x, $d) }

# --- RNF-01: tamaño del ejecutable ---------------------------------------
$mb = (Get-Item $Exe).Length / 1MB
Agregar "RNF-01" "Tamaño del .exe (MB)" (Redondear $mb) "<= 3" ($mb -le 3)

# Cierra instancias previas para medir limpio.
Get-Process -Name $nombre -ErrorAction SilentlyContinue | Stop-Process -Force
Start-Sleep -Seconds 1

# --- RNF-05: arranque (proceso vivo hasta tener ventana/icono) -----------
$sw = [System.Diagnostics.Stopwatch]::StartNew()
$proc = Start-Process -FilePath $Exe -PassThru
while ($sw.ElapsedMilliseconds -lt 5000) {
    $p = Get-Process -Id $proc.Id -ErrorAction SilentlyContinue
    if ($null -eq $p) { throw "brillotray terminó al arrancar (código $($proc.ExitCode))" }
    $p.Refresh()
    if ($p.Responding -and $p.HandleCount -gt 0) { break }
    Start-Sleep -Milliseconds 10
}
$arranqueMs = $sw.ElapsedMilliseconds
Agregar "RNF-05" "Arranque hasta proceso activo (ms; aproximación, ver log para el icono)" $arranqueMs "< 300" ($arranqueMs -lt 300)

Write-Host "Esperando $Espera s para que la app se estabilice..."
Start-Sleep -Seconds $Espera

# --- RNF-02 / RNF-03 / RNF-10: muestras en reposo ------------------------
$ramMb = New-Object System.Collections.Generic.List[double]
$cpuPct = New-Object System.Collections.Generic.List[double]
$handlesAntes = (Get-Process -Id $proc.Id).HandleCount
$nCpu = [Environment]::ProcessorCount
$p0 = Get-Process -Id $proc.Id
$cpu0 = $p0.TotalProcessorTime.TotalSeconds
$t0 = Get-Date

for ($i = 1; $i -le $Muestras; $i++) {
    Start-Sleep -Seconds $Intervalo
    $p = Get-Process -Id $proc.Id -ErrorAction SilentlyContinue
    if ($null -eq $p) { throw "brillotray murió durante la medición (muestra $i)" }
    $ramMb.Add($p.WorkingSet64 / 1MB)
    $cpu1 = $p.TotalProcessorTime.TotalSeconds
    $t1 = Get-Date
    $dt = ($t1 - $t0).TotalSeconds
    if ($dt -gt 0) { $cpuPct.Add(100.0 * ($cpu1 - $cpu0) / $dt / $nCpu) }
    $cpu0 = $cpu1; $t0 = $t1
    if ($i % 12 -eq 0) { Write-Host ("  muestra {0}/{1}: RAM {2:N1} MB" -f $i, $Muestras, $ramMb[-1]) }
}

$ramMax = ($ramMb | Measure-Object -Maximum).Maximum
$ramProm = ($ramMb | Measure-Object -Average).Average
$cpuProm = ($cpuPct | Measure-Object -Average).Average
Agregar "RNF-02" "RAM en reposo, máximo (MB)" (Redondear $ramMax 2) "<= 15" ($ramMax -le 15)
Agregar "RNF-02" "RAM en reposo, promedio (MB)" (Redondear $ramProm 2) "<= 15" ($ramProm -le 15)
Agregar "RNF-03" "CPU en reposo, promedio (%)" (Redondear $cpuProm 4) "< 0.1" ($cpuProm -lt 0.1)

# --- RNF-10: 1000 cambios de brillo por la CLI ---------------------------
Write-Host "Haciendo $Cambios cambios de brillo por la CLI..."
$fallos = 0
for ($i = 0; $i -lt $Cambios; $i++) {
    $valor = if ($i % 2 -eq 0) { 30 } else { 70 }
    & $Exe set "todos=$valor" *> $null
    if ($LASTEXITCODE -ne 0) { $fallos++ }
}
Start-Sleep -Seconds 5
$pf = Get-Process -Id $proc.Id -ErrorAction SilentlyContinue
if ($null -eq $pf) { throw "brillotray murió durante los cambios de brillo" }
$handlesDespues = $pf.HandleCount
$ramFinal = $pf.WorkingSet64 / 1MB
# Margen de 10 handles por ruido del sistema.
Agregar "RNF-10" "HandleCount antes -> después de $Cambios cambios" "$handlesAntes -> $handlesDespues" "estable (±10)" ([math]::Abs($handlesDespues - $handlesAntes) -le 10)
Agregar "RNF-10" "Cambios de brillo con error de CLI" $fallos "0" ($fallos -eq 0)
Agregar "RNF-02" "RAM tras los cambios (MB)" (Redondear $ramFinal 2) "<= 15" ($ramFinal -le 15)

# --- RNF-04 / RNF-06: manuales -------------------------------------------
$resultados.Add([pscustomobject]@{ RNF = "RNF-04"; Medida = "Sin sondeo activo (revisar código + RNF-03)"; Valor = "manual"; Meta = "sin bucles < 1/min"; Pasa = "MANUAL" })
$resultados.Add([pscustomobject]@{ RNF = "RNF-06"; Medida = "Apertura del panel (marca de tiempo en el log)"; Valor = "manual"; Meta = "< 150 ms"; Pasa = "MANUAL" })

# --- Cierre y reporte ----------------------------------------------------
Stop-Process -Id $proc.Id -Force -ErrorAction SilentlyContinue

$tabla = $resultados | Format-Table -AutoSize -Wrap | Out-String
Write-Host ""
Write-Host $tabla

$txt = Join-Path $Salida "resultados-medicion.txt"
$json = Join-Path $Salida "resultados-medicion.json"
$cabecera = "MBrightNess - medición $(Get-Date -Format 'yyyy-MM-dd HH:mm:ss') en $env:COMPUTERNAME`n"
($cabecera + $tabla) | Out-File -Encoding utf8 $txt
$resultados | ConvertTo-Json | Out-File -Encoding utf8 $json
Write-Host "Resultados guardados en $txt y $json"

if (($resultados | Where-Object { $_.Pasa -eq "NO" }).Count -gt 0) {
    Write-Host "Hay RNF fuera de meta." -ForegroundColor Red
    exit 1
}
Write-Host "Todos los RNF medidos están dentro de meta." -ForegroundColor Green
