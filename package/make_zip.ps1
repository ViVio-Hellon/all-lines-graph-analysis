# 配る zip を作る(ランチャーの tool_dist.py と同じ並べ方・名前: 全ライングラフ_<版>.zip の中に 全ライングラフ\)。
#   powershell -File package\make_zip.ps1 -Dir <exe・bat・Start.vbs・README.md を並べたフォルダ> -Out <zip を置く所>
# 版は core/Cargo.toml。exe の情報(ファイルの版・製品の版)と --version が同じでなければ失敗にする。
param([Parameter(Mandatory = $true)][string]$Dir, [Parameter(Mandatory = $true)][string]$Out)
$ErrorActionPreference = 'Stop'
Add-Type -AssemblyName System.IO.Compression, System.IO.Compression.FileSystem
$root = Split-Path -Parent $PSScriptRoot
$version = ''
foreach ($line in [System.IO.File]::ReadAllLines((Join-Path $root 'core/Cargo.toml'))) { if ($line -match '^version = "(.+)"$') { $version = $Matches[1]; break } }
if (-not $version) { throw '版が読めません' }
$Dir = (Resolve-Path -LiteralPath $Dir).Path
$exe = Join-Path $Dir 'AllLinesGraph.exe'
$info = (Get-Item -LiteralPath $exe).VersionInfo
$psi = New-Object System.Diagnostics.ProcessStartInfo
$psi.FileName = $exe; $psi.Arguments = '--version'; $psi.UseShellExecute = $false; $psi.RedirectStandardOutput = $true
$psi.StandardOutputEncoding = New-Object System.Text.UTF8Encoding($false)
$p = [System.Diagnostics.Process]::Start($psi); $said = $p.StandardOutput.ReadToEnd().Trim(); $p.WaitForExit()
Write-Host "core/Cargo.toml $version / FileVersion $($info.FileVersion) / ProductVersion $($info.ProductVersion) / --version $said"
if ($info.FileVersion -ne $version -or $info.ProductVersion -ne $version -or -not $said.EndsWith(" $version")) { throw '版の番号が食い違っています' }
New-Item -ItemType Directory -Force $Out | Out-Null
$zip = Join-Path (Resolve-Path -LiteralPath $Out).Path "全ライングラフ_$version.zip"
if (Test-Path -LiteralPath $zip) { Remove-Item -LiteralPath $zip }
$a = [System.IO.Compression.ZipFile]::Open($zip, 'Create', [System.Text.Encoding]::UTF8)
try {
    foreach ($f in (Get-ChildItem -LiteralPath $Dir -File | Sort-Object Name)) {
        [void][System.IO.Compression.ZipFileExtensions]::CreateEntryFromFile($a, $f.FullName, "全ライングラフ/$($f.Name)")
        Write-Host "  $($f.Name)"
    }
} finally { $a.Dispose() }
Write-Host "$zip"
