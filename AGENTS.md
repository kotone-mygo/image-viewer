## Layout

- The v1 implementation contract is `docs/spec/v1.md`; tickets cite its sections as `§4.6`.
- v1.1's delta spec is `docs/spec/v1.1.md`; read it before implementing v1.1. Its acceptance plan is `docs/acceptance-v1.1.md`.
- v1.2's delta spec is `docs/spec/v1.2.md`; it replaces the still pipeline (view-first, no Pyramid) and the memory model, so read it before touching `decode`, `render` or `app`. Its acceptance plan is `docs/acceptance-v1.2.md`.
- `research/*` and `prototype/*` branches may have a working copy under `.worktrees/` (`git worktree list`); `.worktrees/ui-prototype` is `prototype/ui-layout`. Read files from that checkout.

## Agent skills

### Issue tracker

Issues and specs live as GitHub issues in `kotone-mygo/image-viewer`, using the `gh` CLI. See `docs/agents/issue-tracker.md`.

### Triage labels

The five canonical triage roles use their default label strings: `needs-triage`, `needs-info`, `ready-for-agent`, `ready-for-human`, `wontfix`. See `docs/agents/triage-labels.md`.

### Domain docs

Single-context: one `GLOSSARY.md` at the repo root plus ADRs in `docs/adr/`. See `docs/agents/domain.md`.

### Subagents

When spawning a research or review agent, follow `docs/agents/subagents.md` (dedicated scratch directory, report budget, commit SHA for reviews).

### Environment

WSLg-only, read-only `~/.cargo`, per-call `/tmp`: read `docs/agents/environment.md` before building, running or verifying anything on this machine.
