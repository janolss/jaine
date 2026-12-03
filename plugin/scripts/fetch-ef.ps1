# Downloads the Extension Framework JAR that the plugin is built against and
# checks its SHA-256. Prints the path of the JAR on stdout; use it as -EfJar for
# build.ps1. URL and checksum come from ef.lock (shared with fetch-ef.sh).
# Usage: fetch-ef.ps1 <folder to keep the JAR in>
param([Parameter(Mandatory = $true, Position = 0)][string]$Dest)
$ErrorActionPreference = 'Stop'

$lock = @{}
Get-Content -LiteralPath (Join-Path $PSScriptRoot 'ef.lock') | ForEach-Object {
  if ($_ -match '^([A-Z0-9_]+)=(.*)$') { $lock[$Matches[1]] = $Matches[2].Trim() }
}
$url = $lock['URL']; $sha = $lock['SHA256']
if (-not $url -or -not $sha) { throw 'ef.lock must define URL and SHA256.' }

New-Item -ItemType Directory -Force -Path $Dest | Out-Null
$jar = Join-Path (Resolve-Path -LiteralPath $Dest).Path 'ExtensionFrameworkMaven-2025.2-SNAPSHOT.jar'

function Get-Sha([string]$Path) { (Get-FileHash -Algorithm SHA256 -LiteralPath $Path).Hash.ToLowerInvariant() }

if ((Test-Path -LiteralPath $jar -PathType Leaf) -and (Get-Sha $jar) -eq $sha.ToLowerInvariant()) {
  Write-Output $jar
  exit 0
}
Remove-Item -Force -ErrorAction SilentlyContinue -LiteralPath $jar, "$jar.part"
Invoke-WebRequest -Uri $url -OutFile "$jar.part" -UseBasicParsing | Out-Null
if ((Get-Sha "$jar.part") -ne $sha.ToLowerInvariant()) {
  Remove-Item -Force -LiteralPath "$jar.part"
  [Console]::Error.WriteLine("The Extension Framework JAR at $url does not match the pinned SHA-256.")
  exit 1
}
Move-Item -Force -LiteralPath "$jar.part" -Destination $jar
Write-Output $jar
