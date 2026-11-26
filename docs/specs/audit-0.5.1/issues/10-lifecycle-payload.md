# Snapshot payload of a document closed with No is retired

Status: open
Type: security fix
Owner: main session

In snapshot mode, a dirty document closed with No keeps its backup payload on disk, and
`session.xml` still names it. Owner: the main session (lifecycle rules in AGENTS.md: failing test
first, lifecycle-formal-verify before and after).
