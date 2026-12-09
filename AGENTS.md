## Agent skills

### Issue tracker

Issues and specs live as GitHub issues in `kotone-mygo/image-viewer`, using the `gh` CLI. See `docs/agents/issue-tracker.md`.

### Triage labels

The five canonical triage roles use their default label strings: `needs-triage`, `needs-info`, `ready-for-agent`, `ready-for-human`, `wontfix`. See `docs/agents/triage-labels.md`.

### Domain docs

Single-context: one `GLOSSARY.md` at the repo root plus ADRs in `docs/adr/`. See `docs/agents/domain.md`.

### Environment

WSLg-only, read-only `~/.cargo`, per-call `/tmp`: read `docs/agents/environment.md` before building, running or verifying anything on this machine.
