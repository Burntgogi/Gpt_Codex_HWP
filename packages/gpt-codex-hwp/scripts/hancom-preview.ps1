# Windows PowerShell 5.1. Run directly on trusted local documents only.
[CmdletBinding()]
param(
    [Parameter(Mandatory)][string]$InputPath,
    [Parameter(Mandatory)][string]$OutputPath,
    [ValidateRange(1, 100000)][int]$FirstPage=1,
    [ValidateRange(1, 32)][int]$PageCount=1
)
Set-StrictMode -Version Latest
$ErrorActionPreference="Stop"
Add-Type -AssemblyName System.Drawing
$src=Get-Item -LiteralPath $InputPath
$dst=$ExecutionContext.SessionState.Path.GetUnresolvedProviderPathFromPSPath($OutputPath)
$parent=Split-Path -LiteralPath $dst
if ($src -isnot [IO.FileInfo] -or $src.Extension -notin '.hwpx','.hwp' -or
    $src.Length -gt 512MB -or [IO.Path]::GetExtension($dst) -ne '.svg' -or
    $src.FullName -notmatch '^[A-Za-z]:\\' -or $dst -notmatch '^[A-Za-z]:\\' -or
    $dst.Substring(2).Contains(':') -or [IO.File]::Exists($dst) -or
    ![IO.Directory]::Exists($parent)) {throw 'Invalid local input or destination already exists.'}
$id=[Guid]::NewGuid().ToString('N')
$bmp=Join-Path $parent "$id.bmp"
$tmp=Join-Path $parent "$id.tmp"
$hwp=$null
$stream=$null
$created=$false
$opened=$false
$rendering=$false
try {
    $stream=[IO.File]::Open($tmp,[IO.FileMode]::CreateNew,[IO.FileAccess]::Write,[IO.FileShare]::None)
    $created=$true
    $hwp=New-Object -ComObject HWPFrame.HwpObject
    $opened=$hwp.Open($src.FullName,$src.Extension.Substring(1).ToUpperInvariant(),'')
    if (!$opened) {throw 'Hancom could not open the document.'}
    [void]$hwp.SetPos(0,0,0)
    [void]$hwp.MovePos(2,0,0)
    $pages=[int]$hwp.PageCount
    if ($FirstPage -gt $pages) {throw 'Page outside document.'}
    $last=[Math]::Min($pages,($FirstPage+$PageCount-1))
    # Backfill a fixed-length root header after measuring mixed paper sizes.
    $stream.Write([byte[]]::new(256),0,256)
    $width=0
    $bottom=0
    for($page=$FirstPage; $page -le $last; $page++) {
        if ([IO.File]::Exists($bmp)) {throw 'Temporary file already exists.'}
        $rendering=$true
        [void]$hwp.CreatePageImage($bmp,($page-1),96,24,'bmp')
        if ((Get-Item -LiteralPath $bmp).Length -gt 64MB) {throw 'Page exceeds the render budget.'}
        $image=[Drawing.Bitmap]::new($bmp)
        try {
            $w=$image.Width
            $h=$image.Height
            $width=[Math]::Max($width,$w)
            if ($page -gt $FirstPage) {$bottom+=20}
            $png=[IO.MemoryStream]::new()
            try {
                $image.Save($png,[Drawing.Imaging.ImageFormat]::Png)
                $payload=[Convert]::ToBase64String($png.GetBuffer(),0,[int]$png.Length)
            } finally {$png.Dispose()}
            if ($stream.Length+$payload.Length+512 -gt 128MB) {throw 'Select a shorter page range.'}
            $bytes=[Text.Encoding]::ASCII.GetBytes(('<image x="0" y="{0}" width="{1}" height="{2}" href="data:image/png;base64,{3}"/>' -f $bottom,$w,$h,$payload))
            $stream.Write($bytes,0,$bytes.Length)
            $bottom+=$h
        } finally {$image.Dispose()}
        [IO.File]::Delete($bmp)
        $rendering=$false
    }
    $stream.Write([Text.Encoding]::ASCII.GetBytes('</svg>'),0,6)
    $header=('<svg xmlns="http://www.w3.org/2000/svg" width="{0}" height="{1}" viewBox="0 0 {0} {1}">' -f $width,$bottom).PadRight(256)
    $stream.Position=0
    $stream.Write([Text.Encoding]::ASCII.GetBytes($header),0,256)
    $stream.Flush($true)
    $stream.Dispose()
    [IO.File]::Move($tmp,$dst)
    $created=$false
    [pscustomobject]@{renderer='Hancom';host=[string]$PSVersionTable.PSEdition;process=[Diagnostics.Process]::GetCurrentProcess().ProcessName;psVersion=$PSVersionTable.PSVersion.ToString();is64Bit=[Environment]::Is64BitProcess;hwpVersion=[string]$hwp.Version;pages=$pages;first=$FirstPage;last=$last;dpi=96;path=$dst} | ConvertTo-Json -Compress
} finally {
    if ($stream) {$stream.Dispose()}
    if ($created) {[IO.File]::Delete($tmp)}
    if ($rendering) {[IO.File]::Delete($bmp)}
    if ($hwp) {
        try {if ($opened) {[void]$hwp.Clear(1)}} finally {
            try {[void]$hwp.Quit()} finally {[void][Runtime.InteropServices.Marshal]::FinalReleaseComObject($hwp)}
        }
    }
}
