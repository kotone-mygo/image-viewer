# Subagents

Rules for the agents a session spawns. They start with a fresh context, so the prompt carries the task; these rules carry where the work goes and what comes back.

## Give each agent its own directory

Assign one path per agent: its worktree, or a directory under the repo's scratch area for downloads, screenshots and draft reports. The repo root and the parent's checkout are off limits. The agent's last step is `git status --short`, so anything outside the assigned path shows up before the parent sees it.

## Reports are small

Ask for at most ~40 lines: the answer, the evidence, and a table where one fits. Detail goes in a file under the agent's directory or branch, referenced by path rather than pasted into the message. A parent that reads 1,400 lines to make one decision got a document, not a report.

## Reviews pin a commit

A review agent reviews a tree, not "the work": pass the commit SHA and have it report findings against that tree. While the review runs the parent stops committing and stages explicit paths (never `git add -A`), so the reviewed tree and the findings cannot drift apart.

## Keep working while they run

A running agent's report arrives as a message; use the time for work that does not depend on it, and do not repeat its research inline. A finished agent that gets another message starts a new run: send it only what it could not know.
