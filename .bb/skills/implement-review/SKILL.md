---
name: implement-review
description: Coordinate an authorized BB implementer and independent reviewer through a coding change and final sign-off.
---

# Implement and review

1. **Parent** gives the pair one acceptance checklist, a base commit, and a
   shared isolated worktree. Use `codex-thread` for a Codex pair. For a small,
   routine change, one thread is usually enough.
2. **Implementer** owns edits and commits. When the code is ready, send the
   base, head, and check results directly to the reviewer with `bb thread tell`.
3. **Reviewer** checks the committed range against the checklist and sends
   findings directly to the implementer. Re-check fixes at the updated head.
   Bring blockers or scope decisions to the parent and report the accepted
   head, checks, and remaining limits when done.
4. **Parent** reviews the accepted head, runs the final smoke checks, and
   integrates it. Close tickets when authorized and preserve unrelated work.
