$talkRoot = Split-Path (Split-Path (Split-Path -Parent $MyInvocation.MyCommand.Path) -Parent) -Parent
$motRoot = Split-Path -Parent $talkRoot
$buildWorkflowPath = Join-Path $motRoot '.github\workflows\build-talk.yml'
$releaseArchivePath = Join-Path $talkRoot 'docs\legacy-ci\release-talk-tag.yml.disabled'
$readmePath = Join-Path $talkRoot 'README.md'
$localModelsPath = Join-Path $talkRoot 'docs\LOCAL_SHERPA_MODELS.md'
$localProtocolPath = Join-Path $talkRoot 'docs\LOCAL_STREAMING_ASR_PROTOCOL.md'

function Read-TalkWorkflowText {
    param([Parameter(Mandatory = $true)][string]$Path)

    if (-not (Test-Path -LiteralPath $Path)) {
        return ''
    }

    Get-Content -LiteralPath $Path -Raw -Encoding UTF8
}

Describe 'Talk GitHub Actions contracts' {
    It 'ships the main branch Windows build workflow' {
        Test-Path -LiteralPath $buildWorkflowPath | Should Be $true

        $workflow = Read-TalkWorkflowText -Path $buildWorkflowPath
        $workflow | Should Match 'name:\s*Build Talk'
        $workflow | Should Match 'branches:\s*\r?\n\s*- main'
        $workflow | Should Match 'workflow_dispatch:'
        $workflow | Should Match 'permissions:\s*\r?\n\s*contents:\s*read'
        $workflow | Should Match 'runs-on:\s*windows-latest'
        $workflow | Should Match 'actions/checkout@v5'
        $workflow | Should Match 'dtolnay/rust-toolchain@1\.95\.0'
        $workflow | Should Match 'Swatinem/rust-cache@v2'
        $workflow | Should Match 'working-directory:\s*Talk'
        $workflow | Should Match 'workspaces:\s*Talk -> target'
        $workflow | Should Match 'pull_request:'
        $workflow | Should Match "'Talk/\*\*'"
        $workflow | Should Match 'Mot-Integration\.Tests\.ps1'
        $workflow | Should Match 'GitHub-Actions\.Tests\.ps1'
        $workflow | Should Match 'Invoke-Pester[\s\S]*-EnableExit'
        $workflow | Should Match 'cargo fmt --all -- --check'
        $workflow | Should Match 'sherpa-onnx-prebuilt'
        $workflow | Should Match 'sherpa-onnx-c-api\.lib'
        $workflow | Should Match 'Remove-Item.*sherpa-onnx-prebuilt'
        $workflow | Should Match 'cargo clean -p sherpa-onnx-sys'
        $workflow | Should Match 'cargo test --workspace'
        $workflow | Should Match 'Publish-TalkRelease\.ps1'
        $workflow | Should Match '-ProductProfile'
        $workflow | Should Match '-EmitEvidence'
        $workflow | Should Match 'Test-TalkProductRelease\.ps1'
        $workflow | Should Not Match '-DisablePackagedApiKeyDiscovery'
        $workflow | Should Match '-SkipVerification'
        $workflow | Should Match '-SkipSmoke'
        $workflow | Should Match '-SkipNativePreflight'
        $workflow | Should Match '-SkipNativeReadiness'
        $workflow | Should Match 'api_key_env'
        $workflow | Should Match 'actions/upload-artifact@v6'
    }

    It 'archives the old tag publisher without enabling it in Mot' {
        Test-Path -LiteralPath $releaseArchivePath | Should Be $true
        Test-Path -LiteralPath (Join-Path $motRoot '.github\workflows\release-talk-tag.yml') |
            Should Be $false
        $nestedWorkflows = Join-Path $talkRoot '.github\workflows'
        if (Test-Path -LiteralPath $nestedWorkflows) {
            @(Get-ChildItem -LiteralPath $nestedWorkflows -File).Count | Should Be 0
        }
        $workflow = Read-TalkWorkflowText -Path $buildWorkflowPath
        $workflow | Should Not Match 'contents:\s*write'
        $workflow | Should Not Match 'action-gh-release'
        $workflow | Should Not Match '(?m)^\s*tags:'
    }

    It 'never stores provider or GitHub credentials in workflow source' {
        $workflowText = (Read-TalkWorkflowText -Path $buildWorkflowPath) + "`n" +
            (Read-TalkWorkflowText -Path $releaseArchivePath)

        $workflowText | Should Not Match 'github_pat_'
        $workflowText | Should Not Match 'ghp_[A-Za-z0-9]+'
        $workflowText | Should Not Match 'sk-[A-Za-z0-9_-]{12,}'
        $workflowText | Should Not Match 'api_key\s*='
    }

    It 'keeps release contract fixtures trackable while ignoring only the root release directory' {
        $gitignore = Get-Content -LiteralPath (Join-Path $talkRoot '.gitignore') -Raw -Encoding UTF8
        $gitignore | Should Match '(?m)^/release/\r?$'
        $gitignore | Should Not Match '(?m)^release/\r?$'

        foreach ($relativePath in @(
            'contracts/release/examples/talk-release-manifest.json',
            'contracts/release/examples/talk-release-summary.json',
            'contracts/release/manifest.schema.json',
            'contracts/release/summary.schema.json'
        )) {
            Test-Path -LiteralPath (Join-Path $talkRoot $relativePath) | Should Be $true
        }
    }

    It 'documents the two-file product and automatic first-run ASR bootstrap' {
        $readme = Read-TalkWorkflowText -Path $readmePath
        $models = Read-TalkWorkflowText -Path $localModelsPath
        $protocol = Read-TalkWorkflowText -Path $localProtocolPath

        $readme | Should Match 'contains exactly:\s*```text\s*Talk\.exe\s*talk\.toml'
        $readme | Should Match 'first\s+startup, Talk automatically downloads and verifies'
        $models | Should Match '`?Talk\.exe`? automatically downloads and verifies'
        $models | Should Match '%LOCALAPPDATA%\\Talk\\models\\sherpa-onnx'
        $protocol | Should Match 'embedded (in|inside) `?Talk\.exe`?'
        $protocol | Should Match 'fallback_cloud'
    }
}
