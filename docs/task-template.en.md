# Todoing Task Template

## Purpose

Use this template to record work that must be handled in the future but is unrelated to the
current task and must not expand the current task's scope.

Creating a Todoing task records the need to return to an issue. It **does not authorize execution**.
The task remains in the project's configured intake state until the user explicitly approves it.

The template supports small, medium, large, and very large tasks. The same five sections are
always required; the amount of detail depends on the task's size.

## When to create a separate task

Create a separate record when a discovered issue, improvement, or item of technical debt:

- is outside the agreed result of the current task;
- does not block safe execution of the current task or its mandatory acceptance criteria;
- requires a separate decision or dedicated effort;
- must be retained for later consideration.

Do not defer as ordinary technical debt an issue that creates a safety/security threat, risks data
loss, makes the primary scenario unusable, or causes a mandatory acceptance criterion to fail.
Report such an issue as a blocker and request the user's decision.

## Authoring rules

1. **Todoing title**: name one expected outcome concisely. Avoid vague titles such as "improve the
   project" or "fix everything".
2. **Task body**: contain exactly five top-level sections, in this order:
   `ЗАДАЧА`, `ГРАНИЦЫ`, `КРИТЕРИИ ПРИЁМКИ`, `НЕ ВХОДИТ`, `ОТЧЁТ`.
   Do not rename, remove, reorder, or add top-level sections.
3. Fill every section. If something does not apply, write "Not applicable". If information is
   unavailable, write "Unknown" or "Needs clarification". Do not leave sections blank or invent facts.
4. Separate verified facts from assumptions. Mark assumptions explicitly as hypotheses. Where
   possible, include reproduction steps, file paths, logs, links, or other evidence.
5. Describe the required outcome; do not prescribe an implementation unless the solution is
   already justified and agreed.
6. Write acceptance criteria so a reviewer can determine PASS or FAIL objectively.
7. Include only real constraints and dependencies. Do not create a Todoing dependency for a
   merely topical relationship.
8. Never include secrets, tokens, passwords, personal data, or confidential document contents.
   Refer to a safe location if access to such data is necessary.

## Sizing and decomposition

- **Small task:** one concrete outcome. Keep every section concise; do not invent extra stages or
  checks.
- **Medium task:** one coherent outcome with several bounded changes. List them under
  "ГРАНИЦЫ" and "КРИТЕРИИ ПРИЁМКИ".
- **Large or very large task:** first determine whether the outcome is one indivisible unit of
  acceptance.
  - If it contains multiple independently acceptable outcomes, create a separate Todoing task for
    each outcome. Add dependency edges only where one task genuinely cannot start before another.
  - If it is one coherent outcome, keep one Todoing task and decompose execution into small,
    verifiable stages in its associated specification/plan. Do not create a separate Todoing task
    for every technical step.
  - Never leave a huge task without decomposition and verifiable criteria. Agree the structure
    with the user before authorizing execution.
- If the scope cannot yet be determined, record the uncertainty. Do not present the task as
  execution-ready.

## Execution rules

- Only one agreed task is executed at a time.
- Before execution, the user defines and approves the expected outcome, boundaries, and acceptance
  criteria.
- The executor works only within the agreed boundaries. Autonomous scope expansion, reduction,
  or redefinition is prohibited.
- Newly discovered adjacent issues are recorded as separate Todoing tasks; they do not expand the
  current task.
- Accepted decisions are not revisited without new evidence.
- The executor must not add unsolicited audits, refactoring, cosmetic fixes, optimization, or
  optional checks.
- Change only what is necessary for the agreed outcome and its reliable operation.
- Allow no more than two cycles of targeted corrections. If acceptance criteria still fail,
  stop and report a blocker.
- Technical debt does not automatically block an MVP. Add new mandatory MVP work only with the
  user's approval.
- Start the next task only after the current task is accepted or explicitly recorded as blocked.

In Manifest and Manifest-connected projects, the initial task state is `backlog`. Only the user
may authorize the `backlog → ready` transition. Creating a task, discussing it, or preparing a plan
does not authorize execution. In other projects, use the configured intake state and approval policy.

## Task body template

Copy this block into the Todoing task body. Replace the prompts with verified information. Keep all
five headings and their order.

```text
ЗАДАЧА:
Ожидаемый результат: <the specific state or behavior that must be achieved>
Причина регистрации: <what was discovered and why it is outside the current task>
Контекст и доказательства: <facts, reproduction, paths, logs, links; label hypotheses>
Масштаб и декомпозиция: <small / medium / large / very large; explain decomposition if needed>

ГРАНИЦЫ:
Разрешённые изменения: <components, files, processes, or areas that may be changed>
Ограничения: <what must be preserved, accepted decisions, mandatory conditions>

КРИТЕРИИ ПРИЁМКИ:
1. <observable and verifiable outcome>
2. <check or command and expected result, if applicable>
3. <mandatory regression check, if applicable>

НЕ ВХОДИТ:
- <adjacent issues and work unrelated to the outcome>
- <refactoring, cleanup, optimization, extra audits, and optional checks unless approved>
- <other explicit exclusions>

ОТЧЁТ:
Filled in by the executor after completion. Before execution: Not filled in.
After completion, record: changed files and outcome; checks performed and actual results; result
for each acceptance criterion; side effects; commit/PR or result link; remaining issues (each as
a separate task when needed).
```

## Record readiness check

Before saving the task, verify:

- [ ] The title describes one expected outcome.
- [ ] It is clear why the work is separate from the current task.
- [ ] All five sections are present and filled in or explicitly marked not applicable/unknown.
- [ ] Boundaries and exclusions do not contradict each other.
- [ ] Acceptance criteria are objective and verifiable.
- [ ] A decomposition approach is defined for large work.
- [ ] The task contains no secrets or unnecessary personal data.
- [ ] The task is saved in the intake state and is not treated as authorized for execution.
