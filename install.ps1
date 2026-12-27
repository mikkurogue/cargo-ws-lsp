# Install cargo-ws-lsp on Windows from a GitHub release, verifying its SHA-256 checksum.
#
#   irm https://raw.githubusercontent.com/mikkurogue/cargo-ws-lsp/master/install.ps1 | iex
#   & ([scriptblock]::Create((irm .../install.ps1))) -Version 0.2.0 -Dir C:\tools
#
# Options (or environment variables):
#   -Version TAG   release to install       (CARGO_WS_LSP_VERSION, default: latest)
#   -Dir DIR       where to put the binary  (CARGO_WS_LSP_DIR, default: %LOCALAPPDATA%\cargo-ws-lsp\bin)
#   -NoPath        don't add DIR to the user PATH
# CARGO_WS_LSP_BASE_URL overrides the download location (mirrors, testing).
#
# Works in Windows PowerShell 5.1 and PowerShell 7. The source is ASCII only
# (5.1 reads BOM-less files as ANSI), so glyphs are built from code points.

param(
    [string]$Version = $env:CARGO_WS_LSP_VERSION,
    [string]$Dir = $env:CARGO_WS_LSP_DIR,
    [switch]$NoPath
)

function Install-CargoWsLsp {
    param([string]$Version, [string]$Dir, [bool]$NoPath)

    $ErrorActionPreference = 'Stop'
    $Repo = 'mikkurogue/cargo-ws-lsp'
    $Bin = 'cargo-ws-lsp.exe'
    if (-not $Version) { $Version = 'latest' }
    if (-not $Dir) { $Dir = Join-Path $env:LOCALAPPDATA 'cargo-ws-lsp\bin' }

    # --- output ---------------------------------------------------------------
    # Animations only in an interactive console, so logs and CI stay plain.
    $fancy = ($Host.Name -eq 'ConsoleHost') -and -not [Console]::IsOutputRedirected -and -not $env:NO_COLOR
    if ($fancy) {
        try { [Console]::OutputEncoding = [Text.Encoding]::UTF8 } catch { }
    }
    $check = [string][char]0x2713   # check mark
    $cross = [string][char]0x2717   # ballot x
    $full = [string][char]0x2588    # full block
    $light = [string][char]0x2591   # light shade
    $dot = [string][char]0x00B7     # middle dot
    $spinner = @(0x280B, 0x2819, 0x2839, 0x2838, 0x283C, 0x2834, 0x2826, 0x2827, 0x2807, 0x280F) |
        ForEach-Object { [string][char]$_ }
    $script:frame = 0

    function Clear-Line {
        if ($fancy) { [Console]::Write("`r" + (' ' * ([Console]::WindowWidth - 1)) + "`r") }
    }
    function Write-Ok([string]$text) {
        Clear-Line
        Write-Host "  $check " -ForegroundColor Green -NoNewline
        Write-Host $text
    }
    function Write-Step([string]$text) {
        if ($fancy) {
            Clear-Line
            Write-Host ('  ' + $spinner[$script:frame % 10] + ' ') -ForegroundColor Cyan -NoNewline
            Write-Host $text -NoNewline
            $script:frame++
        } else {
            Write-Host "  $dot $text"
        }
    }
    function Format-Size([double]$bytes) {
        $units = 'B', 'KB', 'MB', 'GB'
        $i = 0
        while ($bytes -ge 1024 -and $i -lt 3) { $bytes /= 1024; $i++ }
        if ($i -eq 0) { return '{0} B' -f [int]$bytes }
        return '{0:N1} {1}' -f $bytes, $units[$i]
    }
    function Write-Bar([string]$label, [long]$done, [long]$total) {
        $width = 28
        Clear-Line
        Write-Host ('  ' + $spinner[$script:frame % 10] + ' ') -ForegroundColor Cyan -NoNewline
        Write-Host "$label " -NoNewline
        if ($total -gt 0) {
            $pct = [Math]::Min(100, [int]($done * 100 / $total))
            $filled = [int]($pct * $width / 100)
            Write-Host ($full * $filled) -ForegroundColor Magenta -NoNewline
            Write-Host ($light * ($width - $filled)) -ForegroundColor DarkGray -NoNewline
            Write-Host (' {0,3}%  ' -f $pct) -NoNewline
            Write-Host ((Format-Size $done) + ' / ' + (Format-Size $total)) -ForegroundColor DarkGray -NoNewline
        } else {
            # Unknown size: a block bouncing across the bar.
            $span = $width - 4
            $pos = $script:frame % (2 * $span)
            if ($pos -ge $span) { $pos = 2 * $span - $pos }
            Write-Host ($light * $pos) -ForegroundColor DarkGray -NoNewline
            Write-Host ($full * 4) -ForegroundColor Magenta -NoNewline
            Write-Host ($light * ($span - $pos)) -ForegroundColor DarkGray -NoNewline
            Write-Host (' ' + (Format-Size $done)) -ForegroundColor DarkGray -NoNewline
        }
        $script:frame++
    }

    # --- downloads ------------------------------------------------------------
    # Windows PowerShell 5.1 may default to TLS 1.0, which GitHub refuses.
    [Net.ServicePointManager]::SecurityProtocol = [Net.ServicePointManager]::SecurityProtocol -bor
        [Net.SecurityProtocolType]::Tls12
    Add-Type -AssemblyName System.Net.Http
    $client = New-Object System.Net.Http.HttpClient
    $client.DefaultRequestHeaders.UserAgent.ParseAdd('cargo-ws-lsp-installer')

    # Stream URL to PATH, drawing a progress bar when LABEL is given.
    function Get-File([string]$url, [string]$path, [string]$label) {
        $response = $client.GetAsync($url, [System.Net.Http.HttpCompletionOption]::ResponseHeadersRead).GetAwaiter().GetResult()
        if (-not $response.IsSuccessStatusCode) {
            throw "HTTP $([int]$response.StatusCode) for $url"
        }
        $total = $response.Content.Headers.ContentLength
        if ($null -eq $total) { $total = 0 }
        $in = $response.Content.ReadAsStreamAsync().GetAwaiter().GetResult()
        $out = [IO.File]::Create($path)
        try {
            $buffer = New-Object byte[] 65536
            $done = 0L
            $timer = [Diagnostics.Stopwatch]::StartNew()
            while (($n = $in.Read($buffer, 0, $buffer.Length)) -gt 0) {
                $out.Write($buffer, 0, $n)
                $done += $n
                if ($fancy -and $label -and $timer.ElapsedMilliseconds -ge 80) {
                    Write-Bar $label $done $total
                    $timer.Restart()
                }
            }
            if ($fancy -and $label) { Write-Bar $label $done $done }
        } finally {
            $out.Dispose()
            $in.Dispose()
        }
    }

    # --- platform -------------------------------------------------------------
    # Only an x86_64 build is published; Windows on ARM runs it emulated.
    $target = 'x86_64-pc-windows-msvc'
    $asset = "cargo-ws-lsp-$target.zip"
    if ($env:CARGO_WS_LSP_BASE_URL) {
        $base = $env:CARGO_WS_LSP_BASE_URL.TrimEnd('/')
    } elseif ($Version -eq 'latest') {
        $base = "https://github.com/$Repo/releases/latest/download"
    } else {
        $base = "https://github.com/$Repo/releases/download/$Version"
    }

    # --- go -------------------------------------------------------------------
    $tmp = Join-Path ([IO.Path]::GetTempPath()) ('cargo-ws-lsp-' + [Guid]::NewGuid().ToString('N'))
    New-Item -ItemType Directory $tmp | Out-Null
    $cursor = $true
    if ($fancy) { try { $cursor = [Console]::CursorVisible; [Console]::CursorVisible = $false } catch { } }
    $current = ''
    try {
        Write-Host ''
        Write-Host '  cargo-ws-lsp' -NoNewline
        Write-Host " $dot $Version $dot $target" -ForegroundColor DarkGray
        Write-Host ''

        $current = 'Fetching checksum'
        Write-Step $current
        Get-File "$base/$asset.sha256" "$tmp\$asset.sha256" ''
        Write-Ok 'Fetched checksum'

        $current = 'Downloading'
        if (-not $fancy) { Write-Step $current }
        Get-File "$base/$asset" "$tmp\$asset" $current
        Write-Ok ("Downloaded $asset (" + (Format-Size (Get-Item "$tmp\$asset").Length) + ')')

        $current = 'Verifying checksum'
        Write-Step $current
        $expected = ((Get-Content -Raw "$tmp\$asset.sha256").Trim() -split '\s+')[0].ToLower()
        $actual = (Get-FileHash -Algorithm SHA256 "$tmp\$asset").Hash.ToLower()
        if (-not $expected -or $expected -ne $actual) {
            throw "Checksum mismatch, not installing`n      expected $expected`n      actual   $actual"
        }
        Write-Ok ('Checksum verified sha256:' + $actual.Substring(0, 16) + '...')

        $current = 'Installing'
        Write-Step $current
        Expand-Archive -Path "$tmp\$asset" -DestinationPath "$tmp\out" -Force
        if (-not (Test-Path "$tmp\out\$Bin")) { throw "Archive does not contain $Bin" }
        New-Item -ItemType Directory -Force $Dir | Out-Null
        $dest = Join-Path $Dir $Bin
        # A running exe can't be overwritten, but it can be renamed: move the
        # old one aside so an editor with the server running doesn't block us.
        if (Test-Path $dest) {
            Remove-Item "$dest.old" -Force -ErrorAction SilentlyContinue
            Move-Item $dest "$dest.old" -Force
        }
        Copy-Item "$tmp\out\$Bin" $dest
        Remove-Item "$dest.old" -Force -ErrorAction SilentlyContinue
        Write-Ok "Installed $dest"

        $userPath = [Environment]::GetEnvironmentVariable('Path', 'User')
        $onPath = ($userPath -split ';') -contains $Dir
        if (-not $onPath -and -not $NoPath) {
            $newPath = if ($userPath) { "$userPath;$Dir" } else { $Dir }
            [Environment]::SetEnvironmentVariable('Path', $newPath, 'User')
            $env:Path = "$env:Path;$Dir"
            Write-Ok 'Added to your user PATH (new terminals pick it up)'
        } elseif (-not $onPath) {
            Write-Host ''
            Write-Host '  ! ' -ForegroundColor Magenta -NoNewline
            Write-Host "$Dir is not on your PATH."
        }
        Write-Host ''
    } catch {
        Clear-Line
        Write-Host "  $cross " -ForegroundColor Red -NoNewline
        $message = $_.Exception.Message
        if ($current -and $current -ne 'Verifying checksum') { $message = "$current failed: $message" }
        Write-Host $message
        Write-Host ''
        # Not `exit`: under `irm | iex` that would close the user's shell.
        throw 'cargo-ws-lsp was not installed'
    } finally {
        if ($fancy) { try { [Console]::CursorVisible = $cursor } catch { } }
        $client.Dispose()
        Remove-Item -Recurse -Force $tmp -ErrorAction SilentlyContinue
    }
}

Install-CargoWsLsp -Version $Version -Dir $Dir -NoPath $NoPath.IsPresent
