# Builds the program and its installer without this PC's folder names in them.
$ErrorActionPreference = 'Stop'
$root = Split-Path $PSScriptRoot
Set-Location $root
$cargoHome = if ($env:CARGO_HOME) { $env:CARGO_HOME } else { "$env:USERPROFILE\.cargo" }
$env:CARGO_ENCODED_RUSTFLAGS = "--remap-path-prefix=$cargoHome=cargo$([char]0x1f)--remap-path-prefix=$root=voice-type"
if (!$env:CARGO) { $env:CARGO = (Get-Command cargo).Source }
node node_modules\@tauri-apps\cli\tauri.js build
if ($LASTEXITCODE) { exit $LASTEXITCODE }
$exe = [Text.Encoding]::ASCII.GetString([IO.File]::ReadAllBytes("$root\src-tauri\target\release\VoiceType.exe"))
foreach ($private in $env:USERPROFILE, $root) {
  if ($exe.Contains($private)) { throw "The program contains the folder name $private" }
}
foreach ($file in Get-ChildItem "$root\src-tauri\target\release\bundle\nsis\*-setup.exe") {
  $hash = [Security.Cryptography.SHA256]::Create().ComputeHash([IO.File]::ReadAllBytes($file.FullName))
  "$($file.Name)`nSHA-256: $([BitConverter]::ToString($hash).Replace('-', ''))"
}
