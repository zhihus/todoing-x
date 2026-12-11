# Todoing Task Template

## Purpose

Use this template to record separate future work discovered outside the current task. Recording it
does not expand the current task and **does not authorize implementation**. It supports any task
size; every body always has exactly five top-level sections in the specified order.

## When to create a separate task

Create a record when an issue or improvement is outside the current agreed outcome, does not block
safe execution or mandatory acceptance, but requires separate effort or a later decision.

A security/safety threat, data-loss risk, unusable primary scenario, or failed mandatory criterion
is a blocker, not deferred debt. Report it to the user and request a decision.

## Authoring rules

1. The Todoing title names one expected outcome; avoid vague wording.
2. Fill all five sections. Use "Not applicable" or "Unknown"/"Needs clarification" as appropriate.
   Never invent facts.
3. Separate facts from hypotheses. Include reproduction, paths, logs, and links when available.
4. Describe the outcome, not the implementation. Include a solution only if justified and agreed.
5. Acceptance criteria must produce an unambiguous PASS/FAIL.
6. Include only real constraints and dependencies. Never include secrets, tokens, passwords, or
   unnecessary personal data.

## Sizing

- **Small:** one outcome; concise, with no artificial stages.
- **Medium:** one coherent outcome; list bounded changes and checks.
- **Large/very large:** create separate Todoing tasks for independently acceptable outcomes; add
  dependencies only for genuine prerequisites. For one coherent outcome, keep one Todoing task and
  decompose execution into small verifiable stages in its linked specification/plan. Do not create
  a Todoing task for every technical step.
- Do not leave large work without decomposition and verifiable criteria. Mark unknown scope as
  needing clarification.

## Execution rules

- Execute one agreed task at a time.
- Before execution, the user approves the outcome, boundaries, and acceptance criteria.
- The executor stays within those boundaries; scope changes require approval.
- Record adjacent issues separately; never use them to expand the current task.
- Do not revisit accepted decisions without new evidence.
- Do not add unsolicited audits, refactoring, cosmetic fixes, optimization, or optional checks.
- Change only what is necessary for the agreed outcome.
- Allow at most two targeted correction cycles. If criteria still fail, stop and report a blocker.
- Technical debt does not automatically block an MVP; new mandatory MVP work requires user approval.
- Start the next task only after acceptance or an explicit blocked decision for the current one.

In Manifest, the initial state is `backlog`; only the user may authorize `backlog → ready`.
Creating, discussing, or planning a task does not authorize execution. Other projects use their
configured intake state and approval policy.

## Task body template

Copy this block into the Todoing task body. Replace prompts with facts; keep all headings and order.

```text
ЗАДАЧА:
Ожидаемый результат: <specific state or behavior>
Причина регистрации: <what was found and why it is outside the current task>
Контекст и доказательства: <facts, reproduction, paths, logs, links; label hypotheses>
Масштаб и декомпозиция: <small / medium / large / very large; explain decomposition>

ГРАНИЦЫ:
Разрешённые изменения: <components, files, and areas>
Ограничения: <what to preserve, accepted decisions, mandatory conditions>

КРИТЕРИИ ПРИЁМКИ:
1. <verifiable outcome>
2. <check and expected result, if applicable>
3. <mandatory regression check, if applicable>

НЕ ВХОДИТ:
- <adjacent issues and work outside the outcome>
- <refactoring, cleanup, optimization, extra audits, optional checks>
- <other explicit exclusions>

ОТЧЁТ:
Filled in by the executor after completion. Before work starts: Not filled in.
After completion: changed files and outcome; checks and actual results; PASS/FAIL per criterion;
side effects; commit/PR or result link; remaining separate tasks.
```

## Save-time checklist

- [ ] One outcome; reason for a separate task is clear.
- [ ] All five sections are filled in or marked unknown/not applicable.
- [ ] Boundaries, exclusions, and criteria are consistent.
- [ ] Large work is decomposed; criteria are verifiable.
- [ ] No secrets or unnecessary personal data.
- [ ] The task remains in the intake state; execution is not authorized.
