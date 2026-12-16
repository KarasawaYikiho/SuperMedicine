# Maintainer guide

Start by checking `git status --short --branch`, `git diff --name-status` and `git diff --cached --name-status`. Preserve unrelated changes, including any already staged.

| Step | Decision |
| --- | --- |
| 1. [Locate the owner](repository-map.md) | Which package implements the behavior? |
| 2. [Trace the entrypoint](entrypoints.md) | Which clients share the operation? |
| 3. [Protect existing features](feature-parity.md) | What must stay compatible? |
| 4. [Verify locally](quality-gates.md) | Which tests or built artifacts prove the change? |
| 5. [Read CI results](ci-workflows.md) | Which commit and workflow were verified? |

Keep published documentation about the current product. Local plans, debug transcripts and generated reports are not release evidence. See [contributing](../../CONTRIBUTING.md) for setup.
