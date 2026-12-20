# 验证真实 checkout 的归属，不调用模型、不打开麦克风、不打包。
$talkRoot = Split-Path (Split-Path (Split-Path -Parent $MyInvocation.MyCommand.Path) -Parent) -Parent
$motRoot = Split-Path -Parent $talkRoot
. (Join-Path $talkRoot 'scripts\Publish-TalkRelease.ps1')

Describe 'Talk source ownership in Mot' {
    It 'uses Mot as the only Git root and tracks ordinary source files' {
        Test-Path -LiteralPath (Join-Path $talkRoot '.git') | Should Be $false
        $actualRoot = (& git -C $talkRoot rev-parse --show-toplevel).Trim()
        $LASTEXITCODE | Should Be 0
        [System.IO.Path]::GetFullPath($actualRoot) |
            Should Be ([System.IO.Path]::GetFullPath($motRoot))
        $entries = @(& git -C $motRoot ls-files --stage -- Talk)
        $LASTEXITCODE | Should Be 0
        $entries.Count | Should BeGreaterThan 170
        ($entries -join "`n") | Should Not Match '(?m)^160000 '
        ($entries -join "`n") | Should Match '100644 [0-9a-f]{40} 0\s+Talk/Cargo.lock'
    }

    It 'does not register Talk as a submodule' {
        $modules = Get-Content -LiteralPath (Join-Path $motRoot '.gitmodules') -Raw -Encoding UTF8
        $modules | Should Not Match '(?im)^\s*\[submodule\s+"Talk"\]'
        $modules | Should Not Match '(?im)^\s*path\s*=\s*Talk\s*$'
    }

    It 'resolves packaging from Mot without changing the Talk Cargo workspace' {
        $context = Resolve-TalkReleaseRepositoryContext -TalkRepoRoot $talkRoot
        $context.RepositoryRoot | Should Be ([System.IO.Path]::GetFullPath($motRoot))
        $context.WorkingDirectory | Should Be $context.RepositoryRoot
        $context.ManifestPath | Should Be 'Talk/Cargo.toml'
        (Get-DefaultTalkReleaseRoot) | Should Be (Join-Path $motRoot 'release\Talk')
    }

    It 'reports Mot source identity while hashing only the Talk source module' {
        $snapshot = Get-TalkSourceSnapshot -TalkRepoRoot $talkRoot
        $head = (& git -C $motRoot rev-parse HEAD).Trim()
        $LASTEXITCODE | Should Be 0
        $snapshot.gitHead | Should Be $head
        $snapshot.fileCount | Should BeGreaterThan 170
        $snapshot.sha256 | Should Match '^[0-9a-f]{64}$'
    }

    It 'ignores runtime caches and both local package output locations' {
        foreach ($path in @(
            'Talk/target/debug/talk.exe',
            'Talk/.runtime/models/model.onnx',
            'Talk/release/example/talk.toml',
            'release/Talk/example/talk.toml'
        )) {
            & git -C $motRoot check-ignore --quiet --no-index -- $path
            $LASTEXITCODE | Should Be 0
        }
        & git -C $motRoot check-ignore --quiet --no-index -- Talk/contracts/release/manifest.schema.json
        $LASTEXITCODE | Should Be 1
    }
}
