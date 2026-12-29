# Renders every icon size straight from the two SVG files, using headless Edge.
# To change the colors, edit voicetyper.svg and voicetyper-small.svg, then run this.
# voicetyper-small.svg is used below 32 px, where letters cannot be read.
$ErrorActionPreference = 'Stop'
$edge = "${env:ProgramFiles(x86)}\Microsoft\Edge\Application\msedge.exe"
$work = Join-Path ([IO.Path]::GetTempPath()) "voicetyper-icons-$PID"
New-Item -ItemType Directory -Force $work, "$PSScriptRoot\tray" | Out-Null
$large = [IO.File]::ReadAllText("$PSScriptRoot\voicetyper.svg").Trim()
$small = [IO.File]::ReadAllText("$PSScriptRoot\voicetyper-small.svg").Trim()
$png = @{}
try {
    $html = @"
<!doctype html><body><pre id="o"></pre><script>
const L = $(ConvertTo-Json $large), S = $(ConvertTo-Json $small), out = [];
const sizes = [16, 20, 24, 32, 40, 48, 64, 128, 256, 512];
let left = sizes.length;
for (const n of sizes) {
  const svg = (n < 32 ? S : L).replace("<svg ", '<svg width="' + n + '" height="' + n + '" ');
  const image = new Image();
  image.onload = () => {
    const canvas = document.createElement("canvas");
    canvas.width = canvas.height = n;
    canvas.getContext("2d").drawImage(image, 0, 0);
    out.push(n + ":" + canvas.toDataURL("image/png").split(",")[1]);
    if (--left === 0) document.getElementById("o").textContent = "BEGIN " + out.join(" ") + " END";
  };
  image.src = "data:image/svg+xml;base64," + btoa(svg);
}
</script>
"@
    [IO.File]::WriteAllText("$work\r.html", $html)
    $page = ([Uri]"$work\r.html").AbsoluteUri
    Start-Process $edge -Wait -WindowStyle Hidden -RedirectStandardOutput "$work\dom.txt" -RedirectStandardError "$work\err.txt" -ArgumentList @(
        '--headless=new', '--disable-gpu', '--no-first-run', "--user-data-dir=`"$work\profile`"", '--virtual-time-budget=5000', '--dump-dom', $page)
    if ([IO.File]::ReadAllText("$work\dom.txt") -notmatch 'BEGIN (\d+:[A-Za-z0-9+/=: ]+) END') { throw "Edge did not render the icons. See $work" }
    foreach ($item in $Matches[1] -split ' ') {
        $size, $data = $item -split ':', 2
        $png[[int]$size] = [Convert]::FromBase64String($data)
    }
} finally {
    if ($png.Count) { Remove-Item -Recurse -Force $work -ErrorAction SilentlyContinue }
}
[IO.File]::WriteAllBytes("$PSScriptRoot\32x32.png", $png[32])
[IO.File]::WriteAllBytes("$PSScriptRoot\128x128.png", $png[128])
[IO.File]::WriteAllBytes("$PSScriptRoot\128x128@2x.png", $png[256])
[IO.File]::WriteAllBytes("$PSScriptRoot\icon.png", $png[512])
foreach ($n in 16, 20, 24, 32, 40, 48) { [IO.File]::WriteAllBytes("$PSScriptRoot\tray\$n.png", $png[$n]) }

$sizes = 16, 20, 24, 32, 40, 48, 64, 128, 256
$stream = New-Object IO.MemoryStream
$ico = New-Object IO.BinaryWriter $stream
foreach ($v in 0, 1, $sizes.Count) { $ico.Write([uint16]$v) }
$offset = 6 + 16 * $sizes.Count
foreach ($n in $sizes) {
    foreach ($v in ($n % 256), ($n % 256), 0, 0) { $ico.Write([byte]$v) }
    $ico.Write([uint16]1); $ico.Write([uint16]32)
    $ico.Write([uint32]$png[$n].Length); $ico.Write([uint32]$offset)
    $offset += $png[$n].Length
}
foreach ($n in $sizes) { $ico.Write([byte[]]$png[$n]) }
[IO.File]::WriteAllBytes("$PSScriptRoot\icon.ico", $stream.ToArray())
"Rendered: $(($png.Keys | Sort-Object) -join ', ') px"