# Agent Instructions

## Project Invariants
- Todoing remains an independent, local-first Rust CLI. Do not make runtime use depend on Manifest, an agent harness, cloud services, or an LLM.
- Preserve user task data. Never overwrite an existing database or configuration, and never perform destructive migration without a dry run and explicit user approval.
- Keep documented compatibility, Windows/Unix behavior, and the Python-compatible CLI unless a separately approved change says otherwise.
- OpenSpec main specifications describe verified current behavior; future behavior belongs in a change proposal until implemented and tested.

## Controlled Project Execution (Mandatory)

Goal: deliver the agreed MVP/release, not eliminate all technical debt.

1. Work on one active task at a time. Before editing, define its expected result, allowed scope/files, acceptance checks, dependencies, and explicit exclusions.
2. The user owns goals, priorities, scope approval, and final acceptance. The Technical Lead (normally ChatGPT or a user-designated reviewer) prepares the task brief, controls scope, and independently reviews results. The Implementing Agent executes only the approved task.
3. Do not start implementation before explicit user approval. Do not add files, refactor, audit adjacent areas, or change accepted decisions unless required by the task or supported by new evidence and approved.
4. Classify every discovered issue:
   - critical security/data-loss risk: stop the unsafe operation and notify the user;
   - blocks the current task: pause that task only;
   - release blocker: record it for release; continue independent work;
   - otherwise: defer it.
   A blocker stops only the task and its actual dependency chain, never the whole project by default.
5. Record deferred issues in the existing Todoing/issue tracker. Do not create a new tracking subsystem. A blocked task may be followed by an independently approved task.
6. Limit corrections to two targeted cycles. If still unresolved, mark the task BLOCKED, record evidence and the minimum remedy, and escalate; do not loop indefinitely.
7. Report changed files, checks actually run and their results, commit/reference, and remaining blockers. Never claim an unrun check passed. The Technical Lead reviews independently; the user decides acceptance.
8. Prioritize MVP and release-critical behavior. Refactoring, optimization, broad audits, and technical debt are separate tasks unless they directly block the approved result.
9. Existing stricter security, OpenSpec/Todoing, branch, review, and publication rules take precedence. This policy does not itself authorize commits, pushes, releases, installs, or configuration changes.

## Personal Data, Confidential Information & Secret Protection (Mandatory)

**Default:** treat real-world data and operational artifacts as restricted until proven safe. A private remote repository is not a safe place for personal or customer data.

1. **Never commit, push, publish, package, or attach** real personal data, customer/employee/third-party data, confidential documents, or secrets to remote repositories, issues, pull requests, releases, CI artifacts, registries, logs, telemetry, or test fixtures.
2. Protected data includes direct or linkable identifiers (names with context, phones, emails, addresses, tax/government IDs, account/payment data, signatures, faces, voice, biometrics, precise location, health, employment, customer and transaction records), source documents/screenshots/dumps containing them, and business-confidential material. Secrets include passwords, API keys/tokens, cookies, private keys, certificates, recovery codes, and credentials.
3. Do not paste unredacted protected data or secrets into online LLMs, prompts, subagents, MCP servers, plugins, APIs, tickets, or external tools. Use an approved local environment and the minimum necessary data. External processing requires separate explicit user approval for the data class and purpose and must still satisfy applicable law and policy. Never transmit credentials or private keys.
4. Keep originals and sensitive working files in approved local-only storage. Exclude them from Git and model context using the repository's ignore controls (for example .gitignore and .llmignore). Ignore rules do not untrack files already in Git: verify tracked files explicitly.
5. Use synthetic, non-identifying examples and fixtures. Prefer reserved test domains such as example.invalid and documented test-number ranges. Do not use real records or merely pseudonymized data that can be re-linked. Do not place identifiers in filenames, branch names, commit messages, or reports.
6. Before every commit, push, package, or release, inspect the complete diff and file list; run the repository's PII/secret checks (for example test_no_pii.py or a secret scanner) and manually review matches and added data. A clean pattern scan alone is not proof of safety.
7. If protected data or a secret is found in a remote artifact, stop further publication/copying and notify the user with the repository, path, revision, data category, and exposure scope—never repeat the actual value. Do not silently rewrite history, force-push, or delete evidence. Exposed credentials must be revoked/rotated through a secure channel. If uncertain, keep the material local and ask before publication.

## Product Boundary and Publication (from main)

Todoing is an independent, standalone product. Read `PRODUCT.md` for its
product boundary and `docs/project-boundaries-and-publication.md` for the
mandatory local-development and GitHub publication rules before changing
project governance or preparing a publication.

Keep consumer-specific orchestration and policy outside Todoing. Manifest and
other projects may use Todoing's documented interfaces, but Todoing must not
be coupled to their internal workflows.

Local development may use multiple branches and local-only supporting files.
Only reviewed, distilled product changes are integrated into and pushed from
the single public branch, `main`. Do not publish local working branches,
personal/customer data, local paths, secrets, temporary files, or unrelated
project material. Do not create private GitHub mirrors. When publication
eligibility is uncertain, keep the material local and ask the user.
