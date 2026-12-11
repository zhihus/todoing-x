# Todoing Task Template

## Purpose

Use this template to record separate future work discovered outside the current task. Recording an
issue does not expand the current task and **does not authorize implementation**.

The template applies to small, medium, large, and very large tasks. Every task body has exactly five
top-level sections in the specified order. Do not rename, remove, reorder, or add sections.

## When to create a task

Create a separate record when an issue, improvement, or technical-debt item:
- is outside the agreed outcome of the current task;
- does not block its safe execution or mandatory acceptance criteria;
- requires a separate decision or dedicated effort;
- must not be forgotten.

A security/safety threat, risk of data loss, unusable primary scenario, or failed mandatory
acceptance criterion is not ordinary deferred debt. Report it as a blocker and request the user's
decision.

## Authoring rules

1. The Todoing title names one expected outcome. Avoid vague titles such as "improve the project"
   or "fix everything".
2. Fill all five sections. Use "Not applicable" when a field does not apply and "Unknown" or
   "Needs clarification" when information is unavailable. Never leave a section blank or invent facts.
3. Separate facts from hypotheses; label hypotheses. Where possible, include reproduction steps,
   paths, logs, links, or other evidence.
4. Describe the outcome, not an imposed implementation. Include a solution only when justified
   and agreed.
5. Acceptance criteria must produce an unambiguous PASS/FAIL. Include exact checks and expected
   results when known.
6. Include only real constraints and dependencies. Do not create a Todoing dependency for a
   merely topical relationship.
7. Never include secrets, tokens, passwords, personal data, or confidential document contents.

## Sizing

- **Small:** one concrete outcome; keep it concise and do not invent stages.
- **Medium:** one coherent outcome; list bounded changes and checks.
- **Large/very large:** if there are several independently acceptable outcomes, create a separate
  Todoing task for each. Add dependencies only for genuine prerequisites. If the outcome is one
  coherent unit, keep one Todoing task and decompose execution into small, verifiable stages in
  its linked specification/plan. Do not create a Todoing task for every technical step.
- Never leave a huge task without decomposition and verifiable criteria. If scope or size is
  unknown, say so; do not present the task as execution-ready.

## Execution rules

- Execute only one agreed task at a time.
- Before work starts, the user approves the outcome, boundaries, and acceptance criteria.
- The executor stays strictly within those boundaries. Scope changes require approval.
- Record adjacent issues separately; never use them to expand the current task.
- Do not revisit accepted decisions without new evidence.
- Do not add unsolicited audits, refactoring, cosmetic fixes, optimization, or optional checks.
- Change only what is necessary for the agreed outcome and its reliable operation.
- Allow at most two cycles of targeted corrections. If criteria still fail, stop and report a blocker.
- Technical debt does not automatically block an MVP. Add mandatory MVP work only with user approval.
- Start the next task only after the current one is accepted or explicitly recorded as blocked.

In Manifest, the initial state is `backlog`; only the user may authorize `backlog → ready`.
Creating, discussing, or planning a task does not authorize execution. Other projects use their
configured intake state and approval policy.

## Task body template

Copy this block into the Todoing task body. Replace prompts with facts. Keep the five headings
and their order.

```text
ЗАДАЧА:
Ожидаемый результат: <the specific state/behavior to achieve>
Причина регистрации: <what was found and why it is outside the current task>
Контекст и доказательства: <facts, reproduction, paths, logs, links; label hypotheses>
Масштаб и декомпозиция: <small / medium / large / very large; explain decomposition>

ГРАНИЦЫ:
Разрешённые изменения: <components, files, and areas allowed to change>
Ограничения: <what to preserve, accepted decisions, and mandatory conditions>

КРИТЕРИИ ПРИЁМКИ:
1. <observable and verifiable outcome>
2. <check/command and expected result, if applicable>
3. <mandatory regression check, if applicable>

НЕ ВХОДИТ:
- <adjacent issues and work outside the expected outcome>
- <refactoring, cleanup, optimization, extra audits, and optional checks>
- <other explicit exclusions>

ОТЧЁТ:
Filled in by the executor after completion. Before work starts: Not filled in.
After completion: changed files and outcome; checks and actual results; PASS/FAIL for each
criterion; side effects; commit/PR or result link; remaining issues (each as a separate task
when needed).
```

## Save-time checklist

- [ ] The title describes one outcome and the reason for a separate record is clear.
- [ ] All five sections are filled in or marked not applicable/unknown.
- [ ] Boundaries and exclusions do not conflict.
- [ ] Criteria are objective; large work is decomposed.
- [ ] No secrets or unnecessary personal data are included.
- [ ] The task remains in the intake state and is not treated as authorized for execution.
