# Reusable agent tasks

These prompts assume the repository is the working directory. Use them individually. Work proceeds in dependency order, with one owner of each change.

## Start or resume

> Read AGENTS.md and PROGRESS.md. Implement the first unblocked step in PLAN.md at the recommended reasoning level. Follow linked specs and exit criteria. Start with a failing test or a reproducible probe, then make the smallest working change. Run applicable checks, review the diff and record evidence and the next action. Do not announce features that are still planned.

## Review a security boundary · extra high

> Review the proposed change against SECURITY.md and the process matrix in docs/ARCHITECTURE.md. Trace a malicious GGUF, web result and model reply from input to sink. Identify which OS control blocks each forbidden path. Check descriptor inheritance, portal flags, cancellation races, DNS, redirects and revoked permission. Run the negative tests with synthetic data. Report findings in severity order with file locations, reproducible evidence and the smallest fix. Call out any claim proven only by mocks.

## Verify resource use · high

> Follow docs/TESTING.md on the installed release Flatpak. Compare the same model, prompt, context and backend with and without the UI overhead in the isolated benchmark. Reproduce minimization, focus loss, active generation, restore, stop and repeated model switches. Confirm process exit and GPU allocation release. Publish only sanitized aggregate results, identify unverified gates and keep system identifiers private.

## Handoff after a blocked step

> Update PROGRESS.md with the step ID, last passing check, exact blocker and smallest safe next test. Keep working on independent tasks if requested. Do not replace a required security property with a warning, a wider permission or an unsupported success claim.
