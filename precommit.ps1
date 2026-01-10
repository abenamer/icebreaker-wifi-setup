Write-Host "Starting precommit check for Wifi Setup Tool..."

Write-Host "Running cargo fmt..."
cargo fmt --all
if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }

Write-Host "Running cargo clippy..."
cargo clippy -- -D warnings
if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }

Write-Host "Running cargo build (release)..."
cargo build --release
if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }

Write-Host "Precommit check completed successfully."
Write-Host ""
Write-Host "-----------------------------------------------------------------------"
Write-Host "  SUCCESS! The codebase is clean and ready to commit."
Write-Host "  "
Write-Host "  SUGGESTION: Copy the output of git status below and ask Copilot:"
Write-Host "  Write a detailed commit message for these changes."
Write-Host "-----------------------------------------------------------------------"
git status
