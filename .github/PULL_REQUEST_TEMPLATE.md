## Summary

<!-- What does this change do and why? -->

## Changes

<!-- Key implementation points, files, and compatibility implications. -->

## Testing

<!-- Commands run and results. Include synthetic evidence only. -->

- [ ] `cargo fmt --all --check`
- [ ] `cargo clippy --workspace --all-targets -- -D warnings`
- [ ] `cargo test --workspace`
- [ ] `pwsh -File scripts/test-tooling.ps1`
- [ ] `pwsh -File scripts/security-check.ps1 -All -History`

## Security checklist

- [ ] No secrets, tokens, personal data, private IP addresses, Tailscale hostnames, or real Claude transcripts/prompts are included.
- [ ] Screenshots and fixtures use synthetic data only.
- [ ] Hook ingestion remains local-only and interactive hooks never auto-approve on failure/timeout.
- [ ] Documentation and `docs/IMPLEMENTATION_STATUS.md` reflect any behavior or limitation changes.
- [ ] Any security-sensitive change has been reviewed with the threat model in mind.

## Related issues

<!-- Closes #123 -->
