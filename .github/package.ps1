$ErrorActionPreference='Stop'
$root=Split-Path -Parent $PSScriptRoot
$cargoText=Get-Content (Join-Path $root 'standalone/Cargo.toml') -Raw
$version=[regex]::Match($cargoText,'(?m)^version\s*=\s*"([0-9]+\.[0-9]+\.[0-9]+)"').Groups[1].Value
if (!$version) { throw 'Cannot read standalone version' }
$dll=Join-Path $root 'target/release/powrprof.dll'
if (!(Test-Path -LiteralPath $dll -PathType Leaf)) { throw "Standalone DLL is missing: $dll" }
$dist=Join-Path $root 'dist'; $stage=Join-Path $dist ('.stage-'+[guid]::NewGuid().ToString('N'))
New-Item -ItemType Directory -Force $stage | Out-Null
try {
  Copy-Item $dll (Join-Path $stage 'powrprof.dll')
  foreach ($name in @('README.md','LICENSE','THIRD-PARTY-NOTICES.txt')) { Copy-Item (Join-Path $root $name) (Join-Path $stage $name) }
  $zip=Join-Path $dist "terrain-persistence-$version-windows.zip"
  Compress-Archive -Path (Join-Path $stage '*') -DestinationPath $zip -Force
  $hash=(Get-FileHash $zip -Algorithm SHA256).Hash.ToLowerInvariant()
  "$hash  $([IO.Path]::GetFileName($zip))" | Set-Content "$zip.sha256" -Encoding ascii
  Get-Item $zip | Select-Object FullName,Length
} finally {
  $resolvedDist=[IO.Path]::GetFullPath($dist)
  $resolvedStage=[IO.Path]::GetFullPath($stage)
  if (!$resolvedStage.StartsWith($resolvedDist+[IO.Path]::DirectorySeparatorChar,[StringComparison]::OrdinalIgnoreCase)) { throw 'Unsafe staging cleanup path' }
  Remove-Item -LiteralPath $resolvedStage -Recurse -Force
}
