# Windows counterpart of build.sh: Maven runs tests and packages the relocated
# JSON dependency into the plugin. Extra arguments are passed on to Maven.
# JAVA_HOME comes from -JavaHome or the environment; -EfJar or EF_JAR names a
# local Extension Framework JAR (see fetch-ef.ps1).
param(
  [string]$JavaHome = $env:JAVA_HOME,
  [string]$EfJar,
  [Parameter(ValueFromRemainingArguments = $true)][string[]]$MavenArgs = @()
)
$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent $PSScriptRoot

if ($JavaHome) {
  $env:JAVA_HOME = $JavaHome
  $env:PATH = (Join-Path $JavaHome 'bin') + [IO.Path]::PathSeparator + $env:PATH
}

# An explicitly empty EF_JAR is an error, as in build.sh.
$efSet = $PSBoundParameters.ContainsKey('EfJar')
if (-not $efSet -and (Test-Path Env:EF_JAR)) { $EfJar = $env:EF_JAR; $efSet = $true }

$mvnArgs = @('-f', (Join-Path $root 'pom.xml'), 'clean', 'package') + $MavenArgs
if ($efSet) {
  if ([string]::IsNullOrEmpty($EfJar) -or -not (Test-Path -LiteralPath $EfJar -PathType Leaf)) {
    [Console]::Error.WriteLine("EF_JAR must identify a readable Extension Framework JAR: $(if ($EfJar) { $EfJar } else { '<empty>' })")
    exit 1
  }
  $efPath = (Resolve-Path -LiteralPath $EfJar).Path
  & jar tf $efPath *> $null
  if ($LASTEXITCODE -ne 0) {
    [Console]::Error.WriteLine("EF_JAR is not a valid readable JAR: $EfJar")
    exit 1
  }
  $mvnArgs += "-Djaine.ef.jar=$efPath"
}

& mvn @mvnArgs
exit $LASTEXITCODE
