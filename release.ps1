[CmdletBinding(SupportsShouldProcess)]
param(
    [Parameter(Position = 0)]
    [ValidatePattern('^(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)$')]
    [string]$Version
)

$ErrorActionPreference = 'Stop'

function Invoke-ReleaseGit {
    & git @args
    if ($LASTEXITCODE -ne 0) {
        throw "git $($args[0]) failed (exit $LASTEXITCODE)."
    }
}

Push-Location $PSScriptRoot
try {
    if ((Invoke-ReleaseGit branch --show-current) -ne 'main') {
        throw 'Switch to main before releasing.'
    }
    if (Invoke-ReleaseGit status --porcelain) {
        throw 'Commit or stash your changes before releasing.'
    }
    $head = Invoke-ReleaseGit rev-parse HEAD
    $remoteRefs = @{}
    Invoke-ReleaseGit ls-remote --refs origin 'refs/heads/main' 'refs/tags/v*' |
        ForEach-Object {
            $commit, $ref = $_ -split '\s+', 2
            $remoteRefs[$ref] = $commit
        }
    if (!$remoteRefs.ContainsKey('refs/heads/main')) {
        throw 'The origin remote has no main branch.'
    }
    & git merge-base --is-ancestor $remoteRefs['refs/heads/main'] $head
    if ($LASTEXITCODE -ne 0) {
        throw 'Update local main from origin and try again.'
    }

    $manifestPath = Join-Path $PSScriptRoot 'Cargo.toml'
    $lockPath = Join-Path $PSScriptRoot 'Cargo.lock'
    $manifest = [IO.File]::ReadAllText($manifestPath)
    $lock = [IO.File]::ReadAllText($lockPath)
    $manifestVersion = [regex]'(?m)(^\[package\]\r?\nname = "desktopnotch"\r?\nversion = ")[0-9.]+(?=")'
    $lockVersion = [regex]'(?m)(^\[\[package\]\]\r?\nname = "desktopnotch"\r?\nversion = ")[0-9.]+(?=")'
    $current = [version]($manifestVersion.Match($manifest).Value.Split('"')[-1])
    if (!$current -or $lockVersion.Match($lock).Value.Split('"')[-1] -ne $current.ToString()) {
        throw 'Cargo.toml and Cargo.lock must agree on the DesktopNotch version.'
    }
    $published = $remoteRefs.Keys |
        Where-Object { $_ -match '^refs/tags/v[0-9]+\.[0-9]+\.[0-9]+$' } |
        ForEach-Object { [version]($_ -replace '^refs/tags/v', '') } |
        Sort-Object -Descending | Select-Object -First 1
    if (!$Version) {
        $Version = if ($published -and $current -le $published) {
            "$($published.Major).$($published.Minor).$($published.Build + 1)"
        } else {
            $current.ToString()
        }
    }
    if ([version]$Version -lt $current -or ($published -and [version]$Version -le $published)) {
        throw "Use a version at least as high as $current and higher than any published tag."
    }

    $tag = "v$Version"
    if (Invoke-ReleaseGit tag --list $tag) {
        $tagCommit = Invoke-ReleaseGit rev-list -n 1 "refs/tags/$tag"
        if ($tagCommit -ne $head -or $current.ToString() -ne $Version) {
            throw "Local tag $tag already points to a different release."
        }
    } else {
        $tagCommit = $null
    }

    if (!$PSCmdlet.ShouldProcess("origin/main and $tag", 'Publish via GitHub Actions')) {
        return
    }
    if ($current.ToString() -ne $Version) {
        $replacement = '${1}' + $Version
        $utf8 = [Text.UTF8Encoding]::new($false)
        [IO.File]::WriteAllText($manifestPath, $manifestVersion.Replace($manifest, $replacement, 1), $utf8)
        [IO.File]::WriteAllText($lockPath, $lockVersion.Replace($lock, $replacement, 1), $utf8)
        Invoke-ReleaseGit add -- Cargo.toml Cargo.lock
        Invoke-ReleaseGit commit -m "chore: release $tag" -- Cargo.toml Cargo.lock
    }
    if (!$tagCommit) {
        Invoke-ReleaseGit tag -a $tag -m "DesktopNotch $tag"
    }
    Invoke-ReleaseGit push --atomic origin 'HEAD:refs/heads/main' "refs/tags/$tag"
    Write-Host "$tag pushed. Follow the Windows Release workflow on GitHub Actions."
} finally {
    Pop-Location
}
