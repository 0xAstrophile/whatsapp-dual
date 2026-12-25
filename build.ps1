# Builds target\release\whatsapp.exe.
# Needs Rust (https://rustup.rs) and the MSVC C++ build tools.
# Picks a Visual Studio install that actually has the x64 desktop libraries, which
# avoids "LNK1104: cannot open file 'msvcrt.lib'" when another install lacks them.
param(
    [ValidateSet("build", "test", "check", "vendor")]
    [string]$Command = "build",
    [switch]$Debug,
    [switch]$Dist,
    [Parameter(ValueFromRemainingArguments = $true)]
    [string[]]$CargoArgs
)
$ErrorActionPreference = "Stop"
if ($Debug -and $Dist) { throw "Use either -Debug or -Dist, not both." }
$cargo = Join-Path $env:USERPROFILE ".cargo\bin\cargo.exe"
if (-not (Test-Path $cargo)) { $cargo = "cargo" }
$profileArgs = @()
if ($Command -eq "build") {
    if ($Dist) { $profileArgs = @("--profile", "dist") }
    elseif (-not $Debug) { $profileArgs = @("--release") }
}

$vcvars = $null
$vswhere = "${env:ProgramFiles(x86)}\Microsoft Visual Studio\Installer\vswhere.exe"
if (Test-Path $vswhere) {
    foreach ($p in & $vswhere -all -products * -property installationPath) {
        $msvc = Get-ChildItem "$p\VC\Tools\MSVC" -Directory -ErrorAction SilentlyContinue |
            Sort-Object Name -Descending | Select-Object -First 1
        if ($msvc -and (Test-Path "$($msvc.FullName)\lib\x64\msvcrt.lib")) {
            $vcvars = "$p\VC\Auxiliary\Build\vcvars64.bat"; break
        }
    }
}
Push-Location $PSScriptRoot
try {
    # Two libraries with small changes (patches\): Cargo.toml's [patch.crates-io] points at
    # vendor\, which is made here from the published crates.
    function Use-PatchedCrate($name, $version, $sha, $patch, $file, $replace) {
        $full = "$name-$version"
        $patch = Join-Path $PSScriptRoot "patches\$patch"
        $dir = Join-Path $PSScriptRoot "vendor\$full"
        $stamp = Join-Path $dir ".whatsapp-rs-patch"
        $stampInput = $sha + "|" + (Get-FileHash $patch -Algorithm SHA256).Hash + "|" + $file + "|" +
            (($replace | ForEach-Object { $_ -join "|" }) -join "`n")
        $sha256 = [Security.Cryptography.SHA256]::Create()
        try {
            $want = [BitConverter]::ToString(
                $sha256.ComputeHash([Text.Encoding]::UTF8.GetBytes($stampInput))
            ).Replace("-", "")
        } finally { $sha256.Dispose() }
        if ((Test-Path $stamp) -and (Get-Content $stamp -Raw).Trim() -eq $want) { return }
        $crate = Join-Path $env:TEMP "$full.crate"
        if (-not ((Test-Path $crate) -and (Get-FileHash $crate -Algorithm SHA256).Hash -eq $sha)) {
            Invoke-WebRequest "https://static.crates.io/crates/$name/$full.crate" -OutFile $crate -UseBasicParsing
            if ((Get-FileHash $crate -Algorithm SHA256).Hash -ne $sha) { throw "$full.crate doesn't match its checksum" }
        }
        if (Test-Path $dir) { Remove-Item $dir -Recurse -Force }
        New-Item -ItemType Directory -Force (Join-Path $PSScriptRoot "vendor") | Out-Null
        tar -xzf $crate -C (Join-Path $PSScriptRoot "vendor")
        if ($LASTEXITCODE -ne 0) { throw "tar failed to extract $full.crate" }
        $utf8 = New-Object Text.UTF8Encoding $false
        $target = Join-Path $dir $file
        [IO.File]::WriteAllText($target, [IO.File]::ReadAllText($target) + [IO.File]::ReadAllText($patch), $utf8)
        foreach ($r in $replace) {
            $target = Join-Path $dir $r[0]
            $src = [IO.File]::ReadAllText($target)
            if (-not $src.Contains($r[1])) { throw "$full`: can't find '$($r[1])' in $($r[0])" }
            [IO.File]::WriteAllText($target, $src.Replace($r[1], $r[2]), $utf8)
        }
        Set-Content $stamp $want
    }
    Use-PatchedCrate "whatsapp-rust" "0.8.0" "204a05d308aa7fc32e53ae4f0ffddce5e4c0722d6676eeb76375b066842e1dd6" "whatsapp-rust-pdo.rs" "src\pdo.rs" @()
    # text boxes: double-click selects one word, and the mouse works in Hebrew; the app can ask which click of a double/triple-click it is
    Use-PatchedCrate "egui" "0.38.0" "e31ec8afef9124ff0d878187fc02023e61af8823e328bbefd4a4c2b112ca438b" "egui-text.rs" "src\text_selection\text_cursor_state.rs" @(
        @("src\text_selection\text_cursor_state.rs", "fn select_word_at(text: &str, ccursor: CCursor) -> CCursorRange {",
          "fn select_word_at(text: &str, ccursor: CCursor) -> CCursorRange {`n    let r = word_range(text, ccursor.index.0, false);`n    CCursorRange::two(CCursor::new(r.start), CCursor::new(r.end))`n}`n`n#[allow(dead_code)]`nfn egui_select_word_at(text: &str, ccursor: CCursor) -> CCursorRange {"),
        @("src\widgets\text_edit\builder.rs", "galley.cursor_from_pos(", "crate::text_selection::text_cursor_state::cursor_from_pos(&galley, "),
        @("src\input_state\mod.rs", "pub(crate) fn press_click_count", "pub fn press_click_count")
    )

    if ($Command -eq "vendor") { return }
    $cargoCommandArgs = @($Command, "--locked") + $profileArgs + @($CargoArgs)
    if ($vcvars) {
        if (-not (Test-Path $vcvars)) { throw "vcvars64.bat not found: $vcvars" }
        $quoted = ($cargoCommandArgs | ForEach-Object { '"' + ($_ -replace '"', '\"') + '"' }) -join " "
        cmd /c "`"$vcvars`" >nul && `"$cargo`" $quoted"
    } else {
        & $cargo @cargoCommandArgs
    }
    if ($LASTEXITCODE -ne 0) {
        throw "cargo $Command failed with exit code $LASTEXITCODE"
    }
} finally { Pop-Location }
