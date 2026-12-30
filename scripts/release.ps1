# Builds the program and its installer without this PC's folder names in them.
$ErrorActionPreference = 'Stop'
$root = Split-Path $PSScriptRoot
Set-Location $root
$cargoHome = if ($env:CARGO_HOME) { $env:CARGO_HOME } else { "$env:USERPROFILE\.cargo" }
$target = if ($env:CARGO_TARGET_DIR) { $env:CARGO_TARGET_DIR } else { "$root\src-tauri\target" }
$env:CARGO_ENCODED_RUSTFLAGS = "--remap-path-prefix=$cargoHome=cargo$([char]0x1f)--remap-path-prefix=$root=voice-type$([char]0x1f)--remap-path-prefix=$target=target"
if (!$env:CARGO) { $env:CARGO = (Get-Command cargo).Source }
node node_modules\@tauri-apps\cli\tauri.js build
if ($LASTEXITCODE) { exit $LASTEXITCODE }
$exe = [Text.Encoding]::ASCII.GetString([IO.File]::ReadAllBytes("$target\release\VoiceType.exe"))
foreach ($private in $env:USERPROFILE, $root, $target) {
  if ($exe.Contains($private)) { throw "The program contains the folder name $private" }
}
foreach ($file in Get-ChildItem "$target\release\bundle\nsis\*-setup.exe") {
  $hash = [Security.Cryptography.SHA256]::Create().ComputeHash([IO.File]::ReadAllBytes($file.FullName))
  "$($file.Name)`nSHA-256: $([BitConverter]::ToString($hash).Replace('-', ''))"
}
