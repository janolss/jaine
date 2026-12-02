# Builds the Windows installer (JAIne_<version>_x64-setup.exe): the agent distribution is
# built first and bundled into the app as the `jaine` folder, then the tray app around it.
# The Windows twin of build.sh. Needs Rust (MSVC), Node.js, Python 3; the plugin also Java 21
# and Maven.
#
#   PLUGIN_JAR=<jar>  uses a plugin JAR that is already built
#   SKIP_PLUGIN=1     builds the app without the plugin ("Aktivera plugin" is then grey)
#
# plugin\scripts\fetch-ef.ps1 and plugin\scripts\build.ps1 are the Windows twins of the
# .sh scripts of the plugin.
$ErrorActionPreference = 'Stop'
$here = Split-Path -Parent $PSScriptRoot
$dist = Join-Path $here 'dist'
if (Test-Path $dist) { Remove-Item -Recurse -Force $dist }
New-Item -ItemType Directory -Path $dist | Out-Null

$pluginJar = $env:PLUGIN_JAR
if (-not $pluginJar -and $env:SKIP_PLUGIN -ne '1') {
  $cache = Join-Path $env:LOCALAPPDATA 'jaine\cache\extension-framework'
  $efJar = & (Join-Path $here '..\plugin\scripts\fetch-ef.ps1') $cache
  if ($LASTEXITCODE -ne 0) { throw 'fetch-ef.ps1 failed' }
  $env:EF_JAR = ($efJar | Select-Object -Last 1)
  & (Join-Path $here '..\plugin\scripts\build.ps1')
  if ($LASTEXITCODE -ne 0) { throw 'plugin build failed' }
  $pluginJar = (Get-ChildItem (Join-Path $here '..\plugin\target') -Filter 'jaine-*.jar' |
    Where-Object { $_.Name -notlike '*-sources*' } | Select-Object -First 1).FullName
}

$builder = Join-Path $here '..\agent-rs\scripts\build_distribution.py'
$target = Join-Path $dist 'jaine'
if ($pluginJar) {
  python $builder $target --plugin-jar $pluginJar
} else {
  Write-Host 'Building without the plugin.'
  python $builder $target
}
if ($LASTEXITCODE -ne 0) { throw 'build_distribution.py failed' }

Push-Location $here
try {
  npm ci
  if ($LASTEXITCODE -ne 0) { throw 'npm ci failed' }
  npm run tauri -- build --bundles nsis
  if ($LASTEXITCODE -ne 0) { throw 'tauri build failed' }
} finally { Pop-Location }
Write-Host "Built: $here\src-tauri\target\release\bundle\"
